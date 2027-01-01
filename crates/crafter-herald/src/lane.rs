//! Herald's own session, beside those of the hive (build spec, section 7.2).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crafter_core::board::Board;
use crafter_core::clock::Clock;
use crafter_core::event::{Event, HeraldState, MessageKind, Phase};
use crafter_core::ids::{MessageId, SessionId};
use crafter_core::model::EffortLevel;
use crafter_core::{CrafterError, ErrorClass, Result};
use crafter_runtime::RuntimeEvent;
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep, sleep_until};

use crate::conversation::Exchange;
use crate::propose::{Handoff, Proposal, asks_for_work};
use crate::remember::{Origin, origin};

const ROLE: &str = include_str!("herald.md");
const SNAPSHOT: usize = 1200;
const MAX_PROPOSALS: usize = 4;
/// The user can take a handoff back in this time.
const UNDO: Duration = Duration::from_secs(3);
const LOOK_AGAIN: Duration = Duration::from_secs(2);
/// How long Herald waits for free memory.
const PATIENCE: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Choice {
    /// What the user calls the assistant.
    pub name: String,
    pub model: Option<String>,
    pub effort: Option<EffortLevel>,
    /// A session never moves to another route.
    pub route: String,
    /// The user's open folder. Claude Code sorts conversations by it.
    pub folder: Option<PathBuf>,
}

pub struct Start {
    pub instructions: String,
    pub prompt: String,
    pub choice: Choice,
    pub resume: Option<String>,
    pub keep_open: bool,
    /// Nothing of it may be written down anywhere.
    pub private: bool,
}

/// What Herald needs from the rest of Crafter.
#[async_trait::async_trait]
pub trait Host: Send + Sync {
    async fn start(&self, start: Start) -> Result<(SessionId, mpsc::Receiver<RuntimeEvent>)>;
    async fn send(&self, session: &SessionId, message: String) -> Result<()>;
    async fn stop(&self, session: &SessionId);
    /// Whether the PC has the memory for one more session.
    fn has_room(&self) -> bool;
    fn choice(&self) -> Choice;
    fn is_private(&self) -> bool;
    /// What the user has accepted about themself, and the rules for conversation.
    fn about_user(&self) -> String;
    /// The summary of the last day's conversation.
    fn last_day(&self) -> String;
    fn keep(&self, exchange: Exchange);
    /// Something about the user. Only what they asked for is used at once.
    fn remember(&self, section: &str, text: &str, origin: Origin) -> Result<()>;
    async fn hand_over(&self, handoff: Handoff) -> Result<()>;
}

pub struct Options {
    pub keep_warm: bool,
    /// A session without a message for this long is closed.
    pub idle_close: Duration,
    /// Remembers the day's conversation.
    pub state: PathBuf,
}

/// The conversation of a day, as Claude Code knows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Talk {
    day: String,
    session: String,
    route: String,
    #[serde(default)]
    folder: Option<PathBuf>,
}

struct Turn {
    text: String,
    /// As it was when the user sent it.
    private: bool,
}

struct Warm {
    session: SessionId,
    events: mpsc::Receiver<RuntimeEvent>,
    choice: Choice,
    day: String,
    private: bool,
}

#[derive(Default)]
struct State {
    /// What the user said in the turn that runs now.
    said: String,
    /// That turn is not written down.
    private: bool,
    /// Made during the turn that runs now.
    proposals: Vec<Proposal>,
    /// The chips under Herald's answers, by card.
    offered: HashMap<MessageId, Vec<Proposal>>,
}

struct Inner {
    host: Arc<dyn Host>,
    board: Arc<Board>,
    clock: Arc<dyn Clock>,
    options: Options,
    state: Mutex<State>,
}

#[derive(Clone)]
pub struct Herald {
    inner: Arc<Inner>,
    turns: mpsc::UnboundedSender<Turn>,
}

/// A session that is to be started.
struct New<'a> {
    prompt: &'a str,
    choice: &'a Choice,
    day: &'a str,
    private: bool,
    /// The conversation to go on with.
    talk: Option<Talk>,
}

/// How a turn ended.
enum End {
    Answered(String),
    Failed {
        class: ErrorClass,
        message: String,
        /// The user has seen part of an answer.
        spoke: bool,
    },
}

impl Herald {
    /// Needs a running tokio.
    pub fn new(
        host: Arc<dyn Host>,
        board: Arc<Board>,
        clock: Arc<dyn Clock>,
        options: Options,
    ) -> Self {
        let (turns, receiver) = mpsc::unbounded_channel();
        let inner = Arc::new(Inner {
            host,
            board,
            clock,
            options,
            state: Mutex::default(),
        });
        tokio::spawn(inner.clone().work(receiver));
        Self { inner, turns }
    }

    /// The user says something. The answer comes on the board.
    pub fn say(&self, text: &str) {
        self.inner
            .board
            .add(MessageKind::User, json!({"text": text}));
        let _ = self.turns.send(Turn {
            text: text.to_owned(),
            private: self.inner.host.is_private(),
        });
    }

    /// For `crafter_status`.
    pub fn status(&self) -> String {
        self.inner.board.snapshot(SNAPSHOT)
    }

    /// From `crafter_propose`.
    pub fn propose(&self, kind: &str, given: &Value) -> std::result::Result<String, String> {
        let proposal = Proposal::read(kind, given)?;
        let mut state = self.inner.lock();
        if state.proposals.len() >= MAX_PROPOSALS {
            return Err("That is enough for one answer.".into());
        }
        state.proposals.push(proposal);
        Ok("The user will see it below your answer and decides.".into())
    }

    /// From `crafter_remember_request`. Crafter looks itself whether the user said it.
    pub fn remember(&self, section: &str, text: &str) -> std::result::Result<String, String> {
        if self.inner.lock().private {
            return Err("Private mode is on, so nothing is kept.".into());
        }
        let said = self.heard();
        let origin = origin(text, &said);
        let done = self.inner.host.remember(section, text, origin);
        done.map_err(|error| error.to_string())?;
        if origin != Origin::Asked {
            return Ok("It waits in the Inbox, where the user decides about it.".into());
        }
        let forget = Proposal::Forget {
            section: section.into(),
            text: text.into(),
        };
        self.inner.lock().proposals.push(forget);
        Ok("Saved. The user sees it with a button to undo it.".into())
    }

    /// The message that Herald answers now.
    pub fn heard(&self) -> String {
        self.inner.lock().said.clone()
    }

    #[cfg(test)]
    pub(crate) fn offer_now(&self, asked: &str) {
        self.inner.offer(asked);
    }

    /// A click on a chip or on a handoff. What is to be done is returned, except for a
    /// handoff, which goes its own way.
    pub async fn act(&self, card: &MessageId, action: &str) -> Result<Option<Proposal>> {
        let gone = || CrafterError::app("This card is no longer open.");
        let message = self.inner.board.message(card).ok_or_else(gone)?;
        if message.kind == MessageKind::Handoff {
            let status = message.fields.get("status").and_then(Value::as_str);
            match (action, status) {
                ("send", Some("pending")) => self.inner.hand_over(card).await?,
                ("undo", Some("undo")) | ("not-now", Some("pending")) => {
                    self.inner.board.patch(card, json!({"status": "cancelled"}));
                }
                _ => return Err(gone()),
            }
            return Ok(None);
        }
        let index: usize = action.parse().map_err(|_| gone())?;
        let proposal = {
            let state = self.inner.lock();
            let offered = state.offered.get(card).and_then(|all| all.get(index));
            offered.cloned().ok_or_else(gone)?
        };
        let mut items = message.fields.get("items").cloned().unwrap_or_default();
        if items[index]["state"] == "done" {
            return Err(gone());
        }
        if !matches!(proposal, Proposal::Note(_)) {
            items[index]["state"] = json!("done");
            self.inner.board.patch(card, json!({"items": items}));
        }
        Ok(Some(proposal))
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn day(&self) -> String {
        let now = self.clock.now().to_zoned_datetime(TimeZone::system());
        now.strftime("%Y-%m-%d").to_string()
    }

    fn show(&self, state: HeraldState, warm: bool, phase: Option<(Phase, &str)>) {
        let model = self.host.choice().model;
        let event = Event::HeraldState { state, model, warm };
        self.board.bus().publish(None, event);
        self.board.voice(phase);
    }

    async fn work(self: Arc<Self>, mut turns: mpsc::UnboundedReceiver<Turn>) {
        let mut warm: Option<Warm> = None;
        let mut last = Instant::now();
        loop {
            let turn = tokio::select! {
                turn = turns.recv() => turn,
                () = sleep_until(last + self.options.idle_close), if warm.is_some() => {
                    self.close(&mut warm).await;
                    self.show(HeraldState::Ready, false, None);
                    continue;
                }
            };
            let Some(turn) = turn else {
                return self.close(&mut warm).await;
            };
            self.turn(&mut warm, turn).await;
            last = Instant::now();
        }
    }

    async fn close(&self, warm: &mut Option<Warm>) {
        if let Some(warm) = warm.take() {
            self.host.stop(&warm.session).await;
        }
    }

    async fn turn(self: &Arc<Self>, warm: &mut Option<Warm>, turn: Turn) {
        let at = self.clock.now();
        {
            let mut state = self.lock();
            state.proposals.clear();
            (state.said, state.private) = (turn.text.clone(), turn.private);
        }
        let typing = self
            .board
            .add(MessageKind::Typing, json!({"agent": "herald"}));
        self.show(
            HeraldState::Thinking,
            warm.is_some(),
            Some((Phase::Thinking, "Thinking")),
        );
        let mut waiting = Some(typing);
        let end = self.ask(warm, &turn, &mut waiting).await;
        if let Some(typing) = waiting {
            self.board.remove(&typing);
        }
        let ready = match end {
            End::Answered(reply) => {
                let proposals = self.offer(&turn.text);
                if !turn.private {
                    self.host.keep(Exchange {
                        at,
                        user: turn.text,
                        reply,
                        proposals,
                    });
                }
                HeraldState::Ready
            }
            End::Failed { class, message, .. } => {
                let card = json!({"agent": "herald", "title": message, "status": "open",
                    "class": class});
                self.board.add(MessageKind::Error, card);
                HeraldState::Error
            }
        };
        self.show(ready, warm.is_some(), None);
    }

    async fn ask(
        &self,
        warm: &mut Option<Warm>,
        turn: &Turn,
        typing: &mut Option<MessageId>,
    ) -> End {
        let Turn { text, private } = turn;
        let (choice, day) = (self.host.choice(), self.day());
        if warm.as_ref().is_some_and(|warm| {
            warm.choice != choice || warm.day != day || warm.private != *private
        }) {
            self.close(warm).await;
        }
        // It is new in every message, so the text before it stays the same for the model.
        let status = self.board.snapshot(SNAPSHOT);
        let prompt = format!("<crafter-status>\n{status}</crafter-status>\n\n{text}");
        if let Some(open) = warm {
            if self.host.send(&open.session, prompt.clone()).await.is_ok() {
                match self.listen(&mut open.events, typing, *private).await {
                    // It ended between two turns. Nothing was said yet, so try once more.
                    End::Failed { spoke: false, .. } => {}
                    end => {
                        if matches!(end, End::Failed { .. }) {
                            self.close(warm).await;
                        }
                        return end;
                    }
                }
            }
            self.close(warm).await;
        }

        let talk = self
            .talk()
            .filter(|talk| !private && talk.day == day)
            .filter(|talk| talk.route == choice.route && talk.folder == choice.folder);
        let new = |talk| New {
            prompt: &prompt,
            choice: &choice,
            day: &day,
            private: *private,
            talk,
        };
        let mut end = self.begin(warm, new(talk.clone()), typing).await;
        if talk.is_some()
            && matches!(&end, End::Failed { spoke: false, class, .. }
                if !matches!(class, ErrorClass::AuthenticationFailure | ErrorClass::PermissionDenied))
        {
            tracing::warn!("the day's conversation could not go on; a new one starts");
            end = self.begin(warm, new(None), typing).await;
        }
        end
    }

    async fn begin(
        &self,
        warm: &mut Option<Warm>,
        new: New<'_>,
        typing: &mut Option<MessageId>,
    ) -> End {
        let failed = |error: CrafterError| End::Failed {
            class: error.class,
            message: error.to_string(),
            spoke: false,
        };
        if let Err(error) = self.wait_for_room().await {
            return failed(error);
        }
        let mut instructions = ROLE.replace("{name}", &new.choice.name);
        for (title, more) in [
            ("About the user", self.host.about_user()),
            (
                "The last conversation, in short",
                match new.talk {
                    None => self.host.last_day(),
                    Some(_) => String::new(),
                },
            ),
        ] {
            if !more.is_empty() {
                instructions.push_str(&format!("\n## {title}\n\n{more}\n"));
            }
        }
        let start = Start {
            instructions,
            prompt: new.prompt.to_owned(),
            choice: new.choice.clone(),
            resume: new.talk.map(|talk| talk.session),
            keep_open: self.options.keep_warm,
            private: new.private,
        };
        let (session, mut events) = match self.host.start(start).await {
            Ok(started) => started,
            Err(error) => return failed(error),
        };
        let end = self.listen(&mut events, typing, new.private).await;
        match end {
            End::Answered(_) if self.options.keep_warm => {
                *warm = Some(Warm {
                    session,
                    events,
                    choice: new.choice.clone(),
                    day: new.day.to_owned(),
                    private: new.private,
                });
            }
            _ => self.host.stop(&session).await,
        }
        end
    }

    /// Herald never takes memory away from an agent that works.
    async fn wait_for_room(&self) -> Result<()> {
        let start = Instant::now();
        while !self.host.has_room() {
            if start.elapsed() > PATIENCE {
                return Err(CrafterError::app(
                    "This PC has too little free memory for an answer now. Close something, or ask again later.",
                ));
            }
            let caption = "Waiting for memory";
            self.show(
                HeraldState::WaitingMemory,
                false,
                Some((Phase::Thinking, caption)),
            );
            sleep(LOOK_AGAIN).await;
        }
        Ok(())
    }

    /// Writes the answer on the board while it comes.
    async fn listen(
        &self,
        events: &mut mpsc::Receiver<RuntimeEvent>,
        typing: &mut Option<MessageId>,
        private: bool,
    ) -> End {
        let mut message: Option<MessageId> = None;
        let mut reply = String::new();
        // The paragraph has come in pieces already.
        let mut streamed = false;
        let mut say = |reply: &mut String, new: &str| {
            let first = !reply.is_empty() && reply.ends_with("\n\n");
            let new = if reply.is_empty() || first {
                new.trim_start_matches('\n')
            } else {
                new
            };
            if new.is_empty() {
                return;
            }
            reply.push_str(new);
            match &message {
                Some(id) => self.board.append(id, new),
                None => {
                    if let Some(typing) = typing.take() {
                        self.board.remove(&typing);
                    }
                    self.show(
                        HeraldState::Streaming,
                        self.options.keep_warm,
                        Some((Phase::Speaking, "Answering")),
                    );
                    let card = json!({"agent": "herald", "text": new});
                    message = Some(self.board.add(MessageKind::Text, card));
                }
            }
        };
        while let Some(event) = events.recv().await {
            match event {
                RuntimeEvent::SessionId(session) if !private => self.remember(session),
                RuntimeEvent::TextDelta(text) => {
                    streamed = true;
                    say(&mut reply, &text);
                }
                RuntimeEvent::Text(text) => {
                    if !std::mem::take(&mut streamed) {
                        say(&mut reply, &text);
                    }
                    if !reply.is_empty() {
                        say(&mut reply, "\n\n");
                    }
                }
                RuntimeEvent::Finished { result } => {
                    if reply.is_empty() {
                        say(&mut reply, &result);
                    }
                    return End::Answered(reply.trim_end().to_owned());
                }
                RuntimeEvent::Failed { class, message } => {
                    return End::Failed {
                        class,
                        message,
                        spoke: !reply.is_empty(),
                    };
                }
                RuntimeEvent::ToolCall { tool, .. } => {
                    let caption = format!("Using {}", tool.trim_start_matches("mcp__crafter__"));
                    let phase = Some((Phase::Thinking, caption.as_str()));
                    self.show(HeraldState::Thinking, self.options.keep_warm, phase);
                }
                RuntimeEvent::SessionId(_)
                | RuntimeEvent::ToolResult { .. }
                | RuntimeEvent::Ready { .. }
                | RuntimeEvent::Truncated
                | RuntimeEvent::Usage { .. } => {}
            }
        }
        End::Failed {
            class: ErrorClass::AgentFailure,
            message: "The session ended before it had answered.".into(),
            spoke: !reply.is_empty(),
        }
    }

    /// Shows what was proposed in this turn.
    fn offer(self: &Arc<Self>, asked: &str) -> Vec<String> {
        let proposals = std::mem::take(&mut self.lock().proposals);
        let labels = proposals.iter().map(Proposal::label).collect();
        let (handoffs, chips): (Vec<_>, Vec<_>) = proposals
            .into_iter()
            .partition(|proposal| matches!(proposal, Proposal::Handoff(_)));
        if !chips.is_empty() {
            let items: Vec<_> = chips
                .iter()
                .enumerate()
                .map(|(index, chip)| {
                    json!({"id": index.to_string(), "label": chip.label(), "icon": chip.icon()})
                })
                .collect();
            let id = MessageId::generate();
            self.lock().offered.insert(id.clone(), chips);
            self.board
                .add_as(id, MessageKind::Chips, json!({"items": items}));
        }
        for proposal in handoffs {
            let Proposal::Handoff(handoff) = &proposal else {
                continue;
            };
            // The Hand never starts by itself.
            let sure = asks_for_work(asked, &self.host.choice().name) && !handoff.hand;
            let status = if sure { "undo" } else { "pending" };
            let card = json!({"title": handoff.title, "goal": handoff.goal, "why": handoff.why,
                "status": status});
            let id = MessageId::generate();
            self.lock().offered.insert(id.clone(), vec![proposal]);
            self.board.add_as(id.clone(), MessageKind::Handoff, card);
            if sure {
                let inner = Arc::clone(self);
                tokio::spawn(async move {
                    sleep(UNDO).await;
                    let card = inner.board.message(&id);
                    let waits = card.is_some_and(|card| {
                        card.fields
                            .get("status")
                            .is_some_and(|status| status == "undo")
                    });
                    if waits && let Err(error) = inner.hand_over(&id).await {
                        let card = json!({"agent": "herald", "title": error.to_string(),
                            "status": "open"});
                        inner.board.add(MessageKind::Error, card);
                    }
                });
            }
        }
        labels
    }

    async fn hand_over(&self, card: &MessageId) -> Result<()> {
        let offered = self.lock().offered.remove(card);
        let handoff = offered
            .into_iter()
            .flatten()
            .find_map(|proposal| match proposal {
                Proposal::Handoff(handoff) => Some(handoff),
                _ => None,
            });
        let handoff = handoff.ok_or_else(|| CrafterError::app("This was sent already."))?;
        self.board.patch(card, json!({"status": "sent"}));
        self.host.hand_over(handoff).await
    }

    fn talk(&self) -> Option<Talk> {
        let text = std::fs::read_to_string(&self.options.state).ok()?;
        serde_json::from_str(&text).ok()
    }

    fn remember(&self, session: String) {
        let Choice { route, folder, .. } = self.host.choice();
        let talk = Talk {
            day: self.day(),
            session,
            route,
            folder,
        };
        if self.talk().as_ref() == Some(&talk) {
            return;
        }
        let text = json!(talk).to_string();
        if let Err(error) = std::fs::write(&self.options.state, text) {
            tracing::warn!(%error, "the conversation will start anew after the next start");
        }
    }
}
