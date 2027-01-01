//! What Crafter knows about the user and their work: the profile, the inbox, playbooks and
//! what comes back often (build spec, sections 16 and 17).

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use crafter_config::{Paths, Settings};
use crafter_core::board::fields;
use crafter_core::clock::{Clock, SystemClock};
use crafter_core::event::{Event, NavBadges};
use crafter_core::{CrafterError, Result};
use crafter_herald::{Exchange, Origin};
use crafter_memory::{Field, Memory, Note, slug};
use crafter_orchestration::{Outcome, Play, Playbook, Role, playbook_note};
use crafter_self::{Habits, Past, Source};
use jiff::tz::TimeZone;
use serde_json::{Value, json};

use crate::vault::Vault;

/// The last runs, for "Save as playbook".
const KEPT_RUNS: usize = 20;
const SHOWN: usize = 12;

pub(crate) struct Blueprint {
    vault: Arc<Vault>,
    pub(crate) habits: Habits,
    min_repeat: usize,
    herald_chars: usize,
    agent_chars: usize,
    /// What the evening job wrote about the day.
    pub(crate) last_day: PathBuf,
    /// The roles that may do steps of a playbook.
    workers: Vec<String>,
    runs: Mutex<VecDeque<Outcome>>,
}

fn no_vault() -> CrafterError {
    CrafterError::app("Connect a vault first.")
}

/// A name such as "uni" for the folder of a playbook.
fn area(project: &str) -> String {
    match slug(project) {
        name if name.is_empty() => "general".into(),
        name => name,
    }
}

impl Blueprint {
    pub(crate) fn new(
        settings: &Settings,
        paths: &Paths,
        vault: &Arc<Vault>,
        roles: &[Role],
    ) -> Self {
        let workers = roles.iter().filter(|role| role.enabled);
        let workers = workers.map(|role| role.id.clone());
        Self {
            vault: vault.clone(),
            habits: Habits::new(paths.state.join("runs.jsonl")),
            min_repeat: settings.workflow.min_repeat as usize,
            herald_chars: settings.self_profile.prompt_chars,
            agent_chars: settings.self_profile.agent_prompt_chars,
            last_day: paths.state.join("last-day.txt"),
            workers: workers
                .filter(|role| !matches!(role.as_str(), "king" | "reviewer"))
                .collect(),
            runs: Mutex::default(),
        }
    }

    fn memory(&self) -> Result<Arc<Memory>> {
        self.vault.memory().ok_or_else(no_vault)
    }

    /// What an agent is told about the user. Nothing while requests go to a gateway.
    pub(crate) fn persona(&self, role: &str) -> String {
        let Ok(memory) = self.memory() else {
            return String::new();
        };
        let longest = match role {
            "herald" | "steward" => self.herald_chars,
            _ => self.agent_chars,
        };
        let mut text = String::new();
        if !self.vault.is_withheld("01-Memory/Self") {
            text = crafter_self::persona(&crafter_self::facts(&memory), role, longest);
        }
        let rules = crafter_self::rules(&memory);
        if !rules.is_empty() {
            text.push_str(&format!("\nRules the user has accepted:\n{rules}"));
        }
        text
    }

    pub(crate) fn last_day(&self) -> String {
        if self.vault.is_withheld("06-Journal") {
            return String::new();
        }
        std::fs::read_to_string(&self.last_day).unwrap_or_default()
    }

    pub(crate) fn remember(&self, section: &str, text: &str, origin: Origin) -> Result<()> {
        let memory = self.memory()?;
        let today = Exchange::path(SystemClock.now(), &TimeZone::system());
        match origin {
            Origin::Asked => {
                let from = memory.path(&today);
                crafter_self::add(&memory, section, text, &Source::Note(&from))?;
            }
            Origin::Mentioned => {
                let why = "You mentioned it in the chat.";
                crafter_self::propose_fact(&memory, section, text, why, None)?;
            }
            Origin::Elsewhere => {
                let why = "Your assistant wanted to remember it.";
                let reason = "Not written by you. It may come from a file, a mail or a page.";
                crafter_self::propose_fact(&memory, section, text, why, Some(reason))?;
            }
        }
        self.publish();
        Ok(())
    }

    pub(crate) fn add_fact(&self, section: &str, text: &str) -> Result<()> {
        crafter_self::add(&*self.memory()?, section, text, &Source::User)?;
        self.publish();
        Ok(())
    }

    pub(crate) fn forget(&self, section: &str, text: &str) -> Result<()> {
        crafter_self::forget(&*self.memory()?, section, text)?;
        self.publish();
        Ok(())
    }

    /// Whether `id` names something of this part, not a card.
    pub(crate) fn owns(id: &str) -> bool {
        id.starts_with("fact:") || id.contains("/05-Inbox/")
    }

    /// A button on the You or Inbox page. Returns work for the hive, if the user wants that.
    pub(crate) fn act(&self, id: &str, action: &str) -> Result<Option<String>> {
        if let Some((section, text)) = id.strip_prefix("fact:").and_then(|id| id.split_once(':')) {
            self.forget(section, text)?;
            return Ok(None);
        }
        let memory = self.memory()?;
        let mut order = None;
        match action {
            "accept" | "reject" => {
                crafter_self::decide(&memory, id, action == "accept")?;
            }
            "done" => drop(crafter_self::settle_capture(&memory, id)?),
            "task" => order = Some(crafter_self::settle_capture(&memory, id)?),
            _ => return Err(CrafterError::app("There is no such button.")),
        }
        self.publish();
        Ok(order)
    }

    /// Learns from a run: counts it, and proposes a playbook when it comes back.
    pub(crate) fn ended(&self, outcome: Outcome) {
        let past = Past {
            at: SystemClock.now(),
            run: outcome.run.0.clone(),
            project: outcome.project.clone(),
            shape: outcome.plan.steps.len().to_string(),
            words: crafter_self::keywords(&outcome.request),
            roles: outcome
                .plan
                .steps
                .iter()
                .map(|step| step.role.clone())
                .collect(),
            tools: outcome.tools.clone(),
            outcome: outcome.status.into(),
            seconds: outcome.took.as_secs(),
            tokens: outcome.tokens,
            playbook: outcome.playbook.clone(),
        };
        if let Err(error) = self.habits.record(&past) {
            tracing::warn!(%error, "a run was not counted");
        }
        let all = self.habits.all();
        if let Some(alike) = crafter_self::recurring(&all, self.min_repeat)
            && !outcome.plan.steps.is_empty()
            && let Err(error) = self.propose_playbook(&outcome, alike.len())
        {
            tracing::warn!(%error, "a playbook was not proposed");
        }
        if let Some(tools) = crafter_self::repeated_tools(&all, self.min_repeat)
            && let Err(error) = self.propose_skill(&tools)
        {
            tracing::warn!(%error, "a skill was not proposed");
        }
        let mut runs = self.runs.lock().unwrap_or_else(PoisonError::into_inner);
        runs.push_back(outcome);
        if runs.len() > KEPT_RUNS {
            runs.pop_front();
        }
        drop(runs);
        self.publish();
    }

    fn propose_playbook(&self, outcome: &Outcome, times: usize) -> Result<()> {
        let memory = self.memory()?;
        let area = area(&outcome.project);
        let mut note = playbook_note(&outcome.title, &outcome.request, &area, &outcome.plan);
        note.set("type", Field::Text("proposal".into()));
        note.set("status", Field::Text("proposed".into()));
        let why = format!("You asked for something like this {times} times in 30 days.");
        note.set("why", Field::Text(why));
        let name = slug(&outcome.title);
        let path = memory.path(&format!("05-Inbox/Proposals/Playbooks/{name}.md"));
        // What was decided once is not asked again.
        if memory.read(&path).is_err() {
            memory.save(&path, &note)?;
        }
        Ok(())
    }

    /// Only from the names of tools, so the user has to say what it is for.
    fn propose_skill(&self, tools: &[String]) -> Result<()> {
        let memory = self.memory()?;
        let plain = |tool: &String| tool.rsplit("__").next().unwrap_or(tool).to_owned();
        let names: Vec<_> = tools.iter().map(plain).collect();
        let title = names.join(", then ");
        let name: String = slug(&names.join(" ")).chars().take(60).collect();
        let steps = names.iter().enumerate();
        let steps = steps.map(|(n, tool)| format!("{}. Use {tool}.\n", n + 1));
        let body = format!(
            "---\nname: {name}\ndescription: Say here when Claude should do this.\n---\n\
            # {title}\n\nWrite after each step what it is for.\n\n{}",
            steps.collect::<String>()
        );
        let why = "Your agents used these tools in this order again and again.";
        let note = Note::new("proposal", &title, why)
            .with("status", "proposed")
            .with("why", why)
            .with(
                "source",
                "Crafter, from the names of the tools in your last runs",
            )
            .with_body(body);
        let path = memory.path(&format!("05-Inbox/Proposals/Skills/{name}.md"));
        // What was decided once is not asked again.
        if memory.read(&path).is_err() {
            memory.save(&path, &note)?;
        }
        Ok(())
    }

    /// From the report card of a run. Returns the new note.
    pub(crate) fn save_playbook(&self, run: &str) -> Result<String> {
        let memory = self.memory()?;
        let runs = self.runs.lock().unwrap_or_else(PoisonError::into_inner);
        let outcome = runs.iter().find(|outcome| outcome.run.0 == run);
        let outcome = outcome.filter(|outcome| !outcome.plan.steps.is_empty());
        let outcome = outcome
            .ok_or_else(|| CrafterError::app("Crafter no longer has the plan of this run."))?;
        let area = area(&outcome.project);
        let note = playbook_note(&outcome.title, &outcome.request, &area, &outcome.plan);
        let path = memory.path(&format!("08-Playbooks/{area}/{}.md", slug(&outcome.title)));
        drop(runs);
        if memory.read(&path).is_ok() {
            let text = "There is a playbook with this name already.";
            return Err(CrafterError::app(text));
        }
        memory.save(&path, &note)?;
        self.publish();
        Ok(path)
    }

    fn playbooks(&self, memory: &Memory) -> Vec<(String, Note)> {
        let mut all = crafter_self::notes_below(memory, &memory.path("08-Playbooks"));
        all.retain(|(_, note)| {
            note.text("type") == "playbook" && note.text("status") != "archived"
        });
        all
    }

    fn read_playbook(&self, note: &Note) -> std::result::Result<Playbook, String> {
        let workers: Vec<_> = self.workers.iter().map(String::as_str).collect();
        Playbook::read(note, &workers)
    }

    /// Finds a playbook by its note or its title and fills it in.
    pub(crate) fn play(&self, name: &str, values: &BTreeMap<String, String>) -> Result<Play> {
        let memory = self.memory()?;
        let all = self.playbooks(&memory);
        let wanted = slug(name);
        let is_it = |(path, note): &&(String, Note)| {
            path == name || !wanted.is_empty() && slug(note.text("title")) == wanted
        };
        let Some((path, note)) = all.iter().find(is_it) else {
            let titles: Vec<_> = all.iter().map(|(_, note)| note.text("title")).collect();
            return Err(CrafterError::app(match titles.as_slice() {
                [] => "There are no playbooks yet.".to_owned(),
                titles => format!("Your playbooks: {}.", titles.join(", ")),
            }));
        };
        let playbook = self.read_playbook(note);
        let playbook = playbook.map_err(|problem| {
            CrafterError::app(format!("{} cannot run: {problem}", note.text("title")))
        })?;
        match playbook.missing(values).as_slice() {
            [] => Ok(playbook.fill(path, values)),
            missing => Err(CrafterError::app(format!(
                "{} needs {}. Start it on the Playbooks page, or write: /play {} {}",
                playbook.title,
                missing.join(", "),
                slug(&playbook.title),
                missing
                    .iter()
                    .map(|name| format!("{name}=... "))
                    .collect::<String>()
            ))),
        }
    }

    /// Sends the lists of the pages.
    pub(crate) fn publish(&self) {
        let Some(memory) = self.vault.memory() else {
            return;
        };
        let items = crafter_self::items(&memory);
        let badges = NavBadges {
            inbox: u32::try_from(items.len()).unwrap_or(u32::MAX),
            ..NavBadges::default()
        };
        let inbox: Vec<_> = items
            .iter()
            .map(|item| {
                json!({"id": item.path, "type": item.kind, "title": item.title,
                    "why": item.why, "status": item.status, "reason": item.reason})
            })
            .collect();
        let captures: Vec<_> = crafter_self::captures(&memory)
            .iter()
            .map(|one| json!({"id": one.path, "text": one.text, "note": one.created}))
            .collect();
        let playbooks = self.playbooks(&memory);
        let shown: Vec<_> = playbooks
            .iter()
            .map(|(path, note)| self.shown(path, note))
            .collect();
        let facts: Vec<_> = crafter_self::facts(&memory)
            .iter()
            .map(|fact| {
                json!({"id": format!("fact:{}:{}", fact.section, fact.text),
                    "section": fact.section, "text": fact.text, "source": fact.source})
            })
            .collect();
        self.vault.bus().publish(
            None,
            Event::StateLoad(fields(json!({
                "inbox": inbox, "badges": badges, "captures": captures, "playbooks": shown,
                "self": facts, "learned": learned(&memory),
            }))),
        );
    }

    fn shown(&self, path: &str, note: &Note) -> Value {
        let mut row = json!({"id": path, "title": note.text("title"),
            "note": note.text("summary"), "status": note.text("status")});
        match self.read_playbook(note) {
            Ok(playbook) => {
                let steps = playbook.steps.iter().zip(1..);
                row["steps"] = steps
                    .map(|(step, n)| json!(format!("{n}. {}: {}", step.role, step.title)))
                    .collect();
                row["params"] = playbook
                    .params
                    .iter()
                    .map(|(name, about)| json!({"name": name, "about": about}))
                    .collect();
            }
            Err(problem) => row["problem"] = json!(problem),
        }
        row
    }
}

/// Lessons and rules, the ones seen most first.
fn learned(memory: &Memory) -> Vec<Value> {
    let mut lessons = crafter_self::notes_below(memory, &memory.path("01-Memory/Lessons"));
    let seen = |note: &Note| note.text("seen").parse::<u32>().unwrap_or(1);
    lessons.retain(|(_, note)| note.text("type") == "lesson");
    lessons.sort_by_key(|(_, note)| std::cmp::Reverse(seen(note)));
    let rules = crafter_self::notes(memory, &memory.path("00-System/Rules/standing"));
    let rules = rules
        .into_iter()
        .filter(|(_, note)| note.text("status") == "active");
    let decisions = crafter_self::notes_below(memory, &memory.path("01-Memory/Decisions"));
    let decisions = decisions
        .into_iter()
        .filter(|(_, note)| note.text("type") == "decision");
    let rows = |all: Vec<(String, Note)>, kind: &str| -> Vec<Value> {
        let about = |note: &Note| match (kind, seen(note)) {
            ("Lesson", 2..) => format!("{kind}, seen {} times", seen(note)),
            _ => kind.to_owned(),
        };
        let row = |(path, note): &(String, Note)| json!({"id": path, "text": note.text("title"), "note": about(note)});
        all.iter().take(SHOWN).map(row).collect()
    };
    [
        rows(rules.collect(), "Rule"),
        rows(lessons, "Lesson"),
        rows(decisions.rev().collect(), "Decision"),
    ]
    .concat()
}
