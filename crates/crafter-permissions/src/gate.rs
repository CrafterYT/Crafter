//! The one place that agents pass before they touch anything: it decides, asks the user
//! with a card, and keeps what the user has allowed.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crafter_core::board::{Board, fields};
use crafter_core::clock::Clock;
use crafter_core::event::{Event, MessageKind, Zone};
use crafter_core::facade::ApprovalDecision;
use crafter_core::ids::{AgentId, MessageId, RunId};
use crafter_core::zones::{
    Decision, Grant, Lasts, Op, Outcome, Policy, Remembered, Rule, Until, ZonedPath, Zones,
    ZonesCommand,
};
use crafter_core::{CrafterError, ErrorClass, Result};
use jiff::{SignedDuration, Timestamp};
use serde_json::{Value, json};
use tokio::sync::oneshot;
use ulid::Ulid;

use crate::engine::{Book, Request, decide};
use crate::places::{Place, expand, holds_secrets, is_sensitive};
use crate::rules::{Document, MAX_REMEMBERED, Store, replace};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asker {
    pub agent: AgentId,
    pub role: String,
    pub run: Option<RunId>,
}

/// What an agent wants to do.
#[derive(Debug, Clone)]
pub struct Ask {
    pub who: Asker,
    pub op: Op,
    pub path: String,
    /// The folder the agent works in, for paths that do not start with a drive.
    pub base: Option<Place>,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Allowed(Place),
    Denied(String),
    /// The user wants a better reason or a narrower request. The agent may ask again once,
    /// with the id of the card.
    Challenged {
        card: MessageId,
        question: String,
    },
}

struct Waiting {
    ask: Ask,
    place: Place,
    kind: MessageKind,
    answer: Option<oneshot::Sender<Verdict>>,
    rounds: Vec<(String, Option<String>)>,
}

struct State {
    book: Book,
    problem: Option<String>,
    waiting: HashMap<MessageId, Waiting>,
    /// Calls that are not about a place. They wait for a yes to exactly this.
    held: HashMap<MessageId, (Asker, oneshot::Sender<bool>)>,
}

pub struct Gate {
    store: Store,
    grants: PathBuf,
    clock: Arc<dyn Clock>,
    board: Arc<Board>,
    state: Mutex<State>,
}

impl Gate {
    /// `always` is locked no matter what the rules say.
    pub fn open(
        rules: PathBuf,
        grants: PathBuf,
        always: &[PathBuf],
        clock: Arc<dyn Clock>,
        board: Arc<Board>,
    ) -> Self {
        let gate = Self {
            store: Store::new(rules),
            grants,
            clock,
            board,
            state: Mutex::new(State {
                book: Book::default(),
                problem: None,
                waiting: HashMap::new(),
                held: HashMap::new(),
            }),
        };
        for path in always {
            gate.lock_always(path);
        }
        let mut state = gate.state();
        match gate.store.load() {
            Ok(document) => {
                state.book.fill(document);
                state.book.grants = gate.old_grants();
            }
            Err(problem) => {
                tracing::error!(problem, "permission rules cannot be read");
                state.problem = Some(problem);
            }
        }
        drop(state);
        gate
    }

    /// Both the path itself and the place a link in it leads to.
    pub fn lock_always(&self, path: &std::path::Path) {
        let text = path.to_string_lossy();
        let mut state = self.state();
        for place in [Place::read(&text, None), Place::resolve(&text, None)] {
            if let Ok(place) = place
                && !state.book.always.contains(&place)
            {
                state.book.always.push(place);
            }
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Only grants with an end time outlive Crafter, because runs do not.
    fn old_grants(&self) -> Vec<(Place, Grant)> {
        let now = self.clock.now();
        let text = std::fs::read(&self.grants).unwrap_or_default();
        let grants: Vec<Grant> = serde_json::from_slice(&text).unwrap_or_default();
        grants
            .into_iter()
            .filter(|grant| matches!(grant.until, Until::At(end) if now < end))
            .filter_map(|grant| Some((Place::read(&grant.path, None).ok()?, grant)))
            .collect()
    }

    fn save_grants(&self, book: &Book) {
        let grants: Vec<_> = book.grants.iter().map(|(_, grant)| grant).collect();
        let saved = serde_json::to_vec(&grants)
            .map_err(std::io::Error::from)
            .and_then(|text| {
                if let Some(folder) = self.grants.parent() {
                    std::fs::create_dir_all(folder)?;
                }
                replace(&self.grants, &text)
            });
        // Without the file a grant only ends sooner.
        if let Err(error) = saved {
            tracing::warn!(%error, "grants not saved");
        }
    }

    pub fn zones(&self) -> Zones {
        self.state().zones()
    }

    fn publish(&self, state: &State) {
        self.board
            .bus()
            .publish(None, Event::ZonesStatus(state.zones()));
    }

    /// What would happen, without asking anybody.
    pub fn check(&self, ask: &Ask) -> (Decision, Option<Place>) {
        let place = Place::resolve(&ask.path, ask.base.as_ref());
        let state = self.state();
        match place {
            Ok(place) => (state.decide(ask, &place, self.clock.now()), Some(place)),
            Err(error) => (locked(error.to_string()), None),
        }
    }

    /// Decides, and in a yellow zone waits for the user.
    pub async fn authorise(&self, ask: Ask) -> Verdict {
        let answer = {
            let place = match Place::resolve(&ask.path, ask.base.as_ref()) {
                Ok(place) => place,
                Err(error) => return Verdict::Denied(error.to_string()),
            };
            let mut state = self.state();
            let decision = state.decide(&ask, &place, self.clock.now());
            match decision.outcome {
                Outcome::Allow => {
                    state.count(decision.grant.as_deref());
                    return Verdict::Allowed(place);
                }
                Outcome::Deny => return Verdict::Denied(decision.reason),
                Outcome::Ask => self.show_card(&mut state, ask, place, MessageKind::Approval),
            }
        };
        answer.await.unwrap_or_else(|_| cancelled())
    }

    /// Asks the user in any case, also where the zone would allow it.
    pub(crate) async fn ask_user(&self, ask: Ask) -> Verdict {
        let answer = {
            let place = match Place::resolve(&ask.path, ask.base.as_ref()) {
                Ok(place) => place,
                Err(error) => return Verdict::Denied(error.to_string()),
            };
            let mut state = self.state();
            let decision = state.decide(&ask, &place, self.clock.now());
            if decision.outcome == Outcome::Deny {
                return Verdict::Denied(decision.reason);
            }
            self.show_card(&mut state, ask, place, MessageKind::Approval)
        };
        answer.await.unwrap_or_else(|_| cancelled())
    }

    /// Shows the user what an agent is about to do, and waits. `card` has the `class`, the
    /// `classLabel`, the `detail` and the whole `preview`. A yes counts once.
    pub async fn hold(&self, who: &Asker, card: Value) -> std::result::Result<(), String> {
        let answer = {
            let mut state = self.state();
            let id = MessageId(Ulid::generate().to_string());
            let mut card = fields(card);
            card.extend(fields(json!({
                "agent": who.agent, "group": who.run, "status": "pending",
            })));
            let (sender, answer) = oneshot::channel();
            state.held.insert(id.clone(), (who.clone(), sender));
            self.board.add_as(id, MessageKind::Action, card.into());
            answer
        };
        match answer.await {
            Ok(true) => Ok(()),
            Ok(false) => Err("The user said no. Do not try it another way.".into()),
            Err(_) => Err("This was cancelled.".into()),
        }
    }

    /// An agent asks for something locked. `card` continues after a challenge.
    pub async fn request_access(&self, ask: Ask, card: Option<MessageId>) -> Verdict {
        let answer = {
            let place = match Place::resolve(&ask.path, ask.base.as_ref()) {
                Ok(place) => place,
                Err(error) => return Verdict::Denied(error.to_string()),
            };
            let mut state = self.state();
            let decision = state.decide(&ask, &place, self.clock.now());
            if decision.outcome == Outcome::Allow {
                return Verdict::Allowed(place);
            }
            if decision.always || state.problem.is_some() {
                return Verdict::Denied(decision.reason);
            }
            match card {
                None if decision.zone == Zone::Red => {
                    self.show_card(&mut state, ask, place, MessageKind::Access)
                }
                None => self.show_card(&mut state, ask, place, MessageKind::Approval),
                Some(card) => match self.answer_challenge(&mut state, &card, ask, place) {
                    Ok(answer) => answer,
                    Err(error) => return Verdict::Denied(error.to_string()),
                },
            }
        };
        answer.await.unwrap_or_else(|_| cancelled())
    }

    fn show_card(
        &self,
        state: &mut State,
        ask: Ask,
        place: Place,
        kind: MessageKind,
    ) -> oneshot::Receiver<Verdict> {
        let id = MessageId(Ulid::generate().to_string());
        let mut card = fields(json!({
            "agent": ask.who.agent,
            "group": ask.who.run,
            "action": ask.op.id(),
            "path": place.as_str(),
            "status": "pending",
        }));
        match kind {
            MessageKind::Access => card.extend(fields(json!({
                "justification": ask.reason,
                "grantLasts": state.book.policy.red_grant_lasts.label(),
                "readOnly": state.book.policy.red_grants_read_only,
                "rounds": [],
            }))),
            _ => card.extend(fields(json!({
                "reason": ask.reason,
                "canRemember": ask.op.can_be_remembered(),
            }))),
        }
        let (sender, answer) = oneshot::channel();
        state.waiting.insert(
            id.clone(),
            Waiting {
                ask,
                place,
                kind,
                answer: Some(sender),
                rounds: Vec::new(),
            },
        );
        self.board.add_as(id, kind, card.into());
        answer
    }

    /// The new request may be narrower, but not wider or for something else.
    fn answer_challenge(
        &self,
        state: &mut State,
        card: &MessageId,
        ask: Ask,
        place: Place,
    ) -> Result<oneshot::Receiver<Verdict>> {
        let refused = || {
            CrafterError::new(
                ErrorClass::PermissionDenied,
                "This does not answer the question on that card.",
            )
        };
        let waiting = state.waiting.get_mut(card).ok_or_else(refused)?;
        let narrower = waiting.place.covers(&place);
        let same_op = waiting.ask.op == ask.op || ask.op == Op::Read;
        let round = waiting.rounds.last_mut().filter(|round| round.1.is_none());
        let (true, true, true, Some(round)) =
            (narrower, same_op, waiting.ask.who == ask.who, round)
        else {
            return Err(refused());
        };
        round.1 = Some(ask.reason.clone());
        let (sender, answer) = oneshot::channel();
        waiting.answer = Some(sender);
        (waiting.ask, waiting.place) = (ask, place);
        let patch = json!({
            "path": waiting.place.as_str(),
            "action": waiting.ask.op.id(),
            "rounds": rounds(&waiting.rounds),
        });
        self.board.patch(card, patch);
        Ok(answer)
    }

    /// The user asks back. The agent answers with a new request.
    pub fn challenge(&self, card: &MessageId, question: &str) -> Result<()> {
        let question = question.trim();
        if question.is_empty() {
            return Err(CrafterError::app("Write what you want to know."));
        }
        let mut state = self.state();
        let waiting = state.waiting.get_mut(card).ok_or_else(gone)?;
        if waiting.kind != MessageKind::Access {
            return Err(gone());
        }
        let Some(answer) = waiting.answer.take() else {
            return Err(CrafterError::app("The agent has not answered yet."));
        };
        waiting.rounds.push((question.to_owned(), None));
        self.board
            .patch(card, json!({"rounds": rounds(&waiting.rounds)}));
        let _ = answer.send(Verdict::Challenged {
            card: card.clone(),
            question: question.to_owned(),
        });
        Ok(())
    }

    pub fn answer(&self, card: &MessageId, choice: ApprovalDecision) -> Result<()> {
        use ApprovalDecision::{
            AllowForRun, AlwaysAllow, ApproveOnce, Deny, GrantOnce, GrantReadOnly,
        };
        let mut guard = self.state();
        let state = &mut *guard;
        if state.held.contains_key(card) {
            if !matches!(choice, ApproveOnce | Deny) {
                return Err(CrafterError::app("That is not an answer to this card."));
            }
            let yes = choice == ApproveOnce;
            let status = if yes { "allowed" } else { "denied" };
            self.board
                .patch(card, json!({"status": status, "choice": choice.id()}));
            if let Some((_, answer)) = state.held.remove(card) {
                let _ = answer.send(yes);
            }
            return Ok(());
        }
        let waiting = state.waiting.get(card).ok_or_else(gone)?;
        let approval = waiting.kind == MessageKind::Approval;
        let fits = match choice {
            Deny => true,
            ApproveOnce | AllowForRun | AlwaysAllow => approval,
            GrantReadOnly | GrantOnce => !approval,
        };
        if !fits {
            return Err(CrafterError::app("That is not an answer to this card."));
        }
        let (ask, place) = (waiting.ask.clone(), waiting.place.clone());
        let now = self.clock.now();
        // The rules may have changed while the card was waiting.
        let decision = state.decide(&ask, &place, now);
        let stricter = approval && decision.outcome == Outcome::Deny;
        let mut allowed = choice != Deny && !decision.always && !stricter;
        let mut note = String::from("The user said no.");
        let mut patch = json!({});
        if allowed {
            let policy = state.book.policy;
            let grant = |ops: Vec<Op>, zone, until| {
                let grant = Grant {
                    id: Ulid::generate().to_string(),
                    agent: ask.who.agent.clone(),
                    path: place.to_string(),
                    ops,
                    zone,
                    until,
                };
                (place.clone(), grant)
            };
            match (choice, &ask.who.run) {
                (AllowForRun, Some(run)) => {
                    let until = Until::Run(run.clone());
                    let grant = grant(vec![ask.op], Zone::Yellow, until);
                    state.book.grants.push(grant);
                }
                (AlwaysAllow, _) => self.remember(&mut state.book, &ask, &place)?,
                (GrantReadOnly, run) => {
                    let ops = match policy.red_grants_read_only {
                        true => vec![Op::Read],
                        false => vec![Op::Read, ask.op],
                    };
                    let lasts = policy.red_grant_lasts;
                    let until = match (lasts.minutes(), run) {
                        (Some(minutes), _) => {
                            let end = now + SignedDuration::from_mins(minutes);
                            Some(Until::At(end))
                        }
                        (None, Some(run)) if lasts == Lasts::Run => Some(Until::Run(run.clone())),
                        _ => None,
                    };
                    if !ops.contains(&ask.op) {
                        allowed = false;
                        note = format!(
                            "The user allows only reading, for {}. {} stays locked.",
                            lasts.label(),
                            ask.op.id()
                        );
                    }
                    if let Some(until) = until {
                        state.book.grants.push(grant(ops, Zone::Red, until));
                    }
                    let reading = match policy.red_grants_read_only {
                        true => "read-only, ",
                        false => "",
                    };
                    patch = json!({"grant": format!("{reading}{}", lasts.label())});
                }
                (GrantOnce, _) => patch = json!({"grant": "once"}),
                _ => {}
            }
            self.save_grants(&state.book);
        } else if choice != Deny {
            note = format!("The rules changed. {}", decision.reason);
        }
        let given = choice != Deny && (allowed || patch.get("grant").is_some());
        let status = match (given, approval) {
            (false, _) => "denied",
            (true, true) => "approved",
            (true, false) => "granted",
        };
        let mut patch = fields(patch);
        patch.insert("status".into(), status.into());
        let choice = if given { choice } else { Deny };
        patch.insert("choice".into(), choice.id().into());
        self.board
            .patch(card, Value::Object(patch.into_iter().collect()));
        if let Some(answer) = state.waiting.remove(card).and_then(|w| w.answer) {
            let _ = answer.send(match allowed {
                true => Verdict::Allowed(place),
                false => Verdict::Denied(note),
            });
        }
        self.publish(state);
        Ok(())
    }

    fn remember(&self, book: &mut Book, ask: &Ask, place: &Place) -> Result<()> {
        if !ask.op.can_be_remembered() {
            return Err(CrafterError::app(
                "Deleting and running programs are always asked for.",
            ));
        }
        if book.remembered.len() >= MAX_REMEMBERED {
            return Err(CrafterError::app(format!(
                "Crafter remembers at most {MAX_REMEMBERED} decisions. Forget one in Zones first."
            )));
        }
        let known = Remembered {
            id: Ulid::generate().to_string(),
            role: ask.who.role.clone(),
            op: ask.op,
            path: place.to_string(),
            until: None,
            used: 0,
        };
        let mut new = book.clone();
        new.remembered.push((place.clone(), known));
        self.store.save(&new.document(), true)?;
        *book = new;
        Ok(())
    }

    /// Withdraws the open questions of an agent that has stopped, and what it was allowed
    /// for its run.
    pub fn end(&self, who: &Asker) {
        let mut guard = self.state();
        let state = &mut *guard;
        let open: Vec<_> = state
            .waiting
            .iter()
            .filter(|(_, waiting)| waiting.ask.who == *who)
            .map(|(id, _)| id.clone())
            .collect();
        let held = state.held.iter().filter(|(_, (asker, _))| asker == who);
        let held: Vec<_> = held.map(|(id, _)| id.clone()).collect();
        for id in open.into_iter().chain(held) {
            state.waiting.remove(&id);
            state.held.remove(&id);
            self.board.patch(&id, json!({"status": "cancelled"}));
        }
        state.book.grants.retain(|(_, grant)| {
            grant.agent != who.agent
                || !matches!(&grant.until, Until::Run(run) if who.run.as_ref() == Some(run))
        });
        self.save_grants(&state.book);
        self.publish(state);
    }

    /// Takes grants off the list that have run out. They stopped counting when they did.
    pub fn sweep(&self) {
        let now = self.clock.now();
        let mut state = self.state();
        let before = state.book.grants.len();
        let running = |grant: &Grant| !matches!(grant.until, Until::At(end) if end <= now);
        state.book.grants.retain(|(_, grant)| running(grant));
        if state.book.grants.len() != before {
            self.save_grants(&state.book);
            self.publish(&state);
        }
    }

    /// When the next grant runs out.
    pub fn next_end(&self) -> Option<Timestamp> {
        let state = self.state();
        let ends = state.book.grants.iter().filter_map(|(_, g)| match g.until {
            Until::At(end) => Some(end),
            Until::Run(_) => None,
        });
        ends.min()
    }

    pub fn handle(&self, command: ZonesCommand) -> Result<()> {
        let mut state = self.state();
        if command == ZonesCommand::Repair {
            if state.problem.is_some() {
                state.book.fill(self.store.repair()?);
                state.problem = None;
                self.publish(&state);
            }
            return Ok(());
        }
        if state.problem.is_some() {
            return Err(CrafterError::app(
                "The permission rules must be repaired first.",
            ));
        }
        let mut book = state.book.clone();
        match command {
            ZonesCommand::SetRule { path, zone } => {
                let place = Place::resolve(&expand(&path), None)?;
                if book.is_always_locked(&place) {
                    return Err(CrafterError::app(
                        "This location is always locked to agents.",
                    ));
                }
                book.rules.retain(|(at, _)| *at != place);
                book.rules.push((place, zone));
                book.rules.sort_by(|a, b| a.0.cmp(&b.0));
            }
            ZonesCommand::RemoveRule(path) => {
                let place = Place::read(&path, None)?;
                book.rules.retain(|(at, _)| *at != place);
            }
            ZonesCommand::SetPolicy(policy) => book.policy = policy,
            ZonesCommand::Forget(id) => book.remembered.retain(|(_, known)| known.id != id),
            ZonesCommand::Revoke(id) => {
                state.book.grants.retain(|(_, grant)| grant.id != id);
                self.save_grants(&state.book);
                self.publish(&state);
                return Ok(());
            }
            ZonesCommand::Repair => return Ok(()),
        }
        self.store.save(&book.document(), true)?;
        state.book = book;
        self.publish(&state);
        Ok(())
    }

    /// Saves how often remembered decisions were used.
    pub fn close(&self) {
        let state = self.state();
        if state.problem.is_none()
            && state
                .book
                .remembered
                .iter()
                .any(|(_, known)| known.used > 0)
            && let Err(error) = self.store.save(&state.book.document(), false)
        {
            tracing::warn!(%error, "use of remembered decisions not saved");
        }
    }

    /// What the user typed, and what counts there.
    pub fn look_at(&self, path: &str) -> Result<ZonedPath> {
        let place = Place::resolve(&expand(path), None)?;
        let mut seen = self.state().zoned(&place);
        seen.sensitive = is_sensitive(&place);
        seen.secrets = holds_secrets(&place);
        Ok(seen)
    }

    /// The folders in a folder, or the drives.
    pub fn folders(&self, path: &str) -> Result<Vec<ZonedPath>> {
        let mut places = Vec::new();
        if path.is_empty() {
            let drives = ('A'..='Z').map(|drive| format!(r"{drive}:\"));
            let there = drives.filter(|drive| std::path::Path::new(drive).is_dir());
            places.extend(there.filter_map(|drive| Place::read(&drive, None).ok()));
        } else {
            let folder = Place::read(path, None)?;
            let entries = std::fs::read_dir(folder.as_path()).map_err(|e| {
                CrafterError::app(format!("{folder} cannot be opened.")).with_source(e)
            })?;
            for entry in entries.flatten() {
                use std::os::windows::fs::MetadataExt;
                const HIDDEN_SYSTEM: u32 = 0x2 | 0x4;
                let Ok(about) = entry.metadata() else {
                    continue;
                };
                if !about.is_dir() || about.file_attributes() & HIDDEN_SYSTEM == HIDDEN_SYSTEM {
                    continue;
                }
                let path = entry.path();
                places.extend(path.to_str().and_then(|path| Place::read(path, None).ok()));
            }
            places.sort();
        }
        let state = self.state();
        Ok(places.iter().map(|place| state.zoned(place)).collect())
    }

    pub(crate) fn zone_of(&self, place: &Place) -> Zone {
        self.state().zoned(place).zone
    }

    /// A locked place inside a folder that is not locked itself.
    pub(crate) fn locked_inside(&self, folder: &Place) -> Option<Place> {
        let state = self.state();
        let red = state
            .book
            .rules
            .iter()
            .filter(|(_, zone)| *zone == Zone::Red);
        red.map(|(place, _)| place)
            .chain(&state.book.always)
            .find(|place| folder.covers(place) && *place != folder)
            .cloned()
    }

    pub(crate) fn locked_places(&self) -> Vec<Place> {
        let state = self.state();
        let red = state
            .book
            .rules
            .iter()
            .filter(|(_, zone)| *zone == Zone::Red);
        let red = red.map(|(place, _)| place);
        red.chain(&state.book.always).cloned().collect()
    }

    /// The zone of a path, for lists that show it. Red if it cannot be told.
    pub fn zone(&self, path: &str) -> Zone {
        Place::resolve(path, None).map_or(Zone::Red, |place| self.state().zoned(&place).zone)
    }

    pub fn policy(&self) -> Policy {
        self.state().book.policy
    }
}

impl State {
    fn decide(&self, ask: &Ask, place: &Place, now: Timestamp) -> Decision {
        if self.problem.is_some() {
            return locked(
                "Permission rules could not be read. Everything is locked until they are fixed."
                    .into(),
            );
        }
        let request = Request {
            agent: &ask.who.agent,
            role: &ask.who.role,
            run: ask.who.run.as_ref(),
            op: ask.op,
            place,
        };
        decide(&request, &self.book, now)
    }

    fn count(&mut self, id: Option<&str>) {
        let known = self.book.remembered.iter_mut();
        if let Some((_, known)) = known.into_iter().find(|(_, k)| Some(k.id.as_str()) == id) {
            known.used = known.used.saturating_add(1);
        }
    }

    fn zones(&self) -> Zones {
        let document = self.book.document();
        Zones {
            rules: document.rules,
            policy: document.policy,
            remembered: document.remembered,
            grants: self.book.grants.iter().map(|(_, g)| g.clone()).collect(),
            problem: self.problem.clone(),
        }
    }

    fn zoned(&self, place: &Place) -> ZonedPath {
        let always = self.book.is_always_locked(place) || self.problem.is_some();
        let (zone, rule) = self.book.zone(place);
        ZonedPath {
            path: place.to_string(),
            name: match place.is_root() {
                true => place.to_string(),
                false => place
                    .as_str()
                    .rsplit('\\')
                    .next()
                    .unwrap_or_default()
                    .into(),
            },
            zone: if always { Zone::Red } else { zone },
            rule: rule.filter(|_| !always).map(ToString::to_string),
            own: !always && rule == Some(place),
            always,
            sensitive: false,
            secrets: false,
        }
    }
}

impl Book {
    pub(crate) fn fill(&mut self, document: Document) {
        // They were checked when the file was read.
        let place = |path: &str| Place::read(path, None).ok();
        self.rules = document
            .rules
            .into_iter()
            .filter_map(|rule: Rule| Some((place(&rule.path)?, rule.zone)))
            .collect();
        self.remembered = document
            .remembered
            .into_iter()
            .filter_map(|known| Some((place(&known.path)?, known)))
            .collect();
        self.policy = document.policy;
    }

    fn document(&self) -> Document {
        let rules = self.rules.iter().map(|(place, zone)| Rule {
            path: place.to_string(),
            zone: *zone,
        });
        let remembered = self.remembered.iter().map(|(_, known)| known.clone());
        Document::new(rules.collect(), self.policy, remembered.collect())
    }
}

fn locked(reason: String) -> Decision {
    Decision {
        outcome: Outcome::Deny,
        zone: Zone::Red,
        rule: None,
        grant: None,
        always: true,
        reason,
    }
}

fn gone() -> CrafterError {
    CrafterError::app("Nobody waits for this answer any more.")
}

fn cancelled() -> Verdict {
    Verdict::Denied("The request was withdrawn.".into())
}

fn rounds(rounds: &[(String, Option<String>)]) -> Value {
    let round = |(question, answer): &(String, Option<String>)| json!({"question": question, "answer": answer.as_deref().unwrap_or("…")});
    rounds.iter().map(round).collect()
}
