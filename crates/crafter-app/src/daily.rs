//! Jobs, reminders and the journal (build spec, sections 18 and 19). What is written here
//! are only Crafter's own notes. Everything else is left to the user.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crafter_config::{Paths, Settings, set_setting};
use crafter_core::board::{Board, fields};
use crafter_core::clock::Clock;
use crafter_core::event::{Event, Fields, MessageKind};
use crafter_core::ids::{AgentId, MessageId};
use crafter_core::{CrafterError, Result};
use crafter_herald::{Exchange, Origin, origin};
use crafter_journal::{Journal, app_name, by_app, length, look};
use crafter_memory::{Memory, Note, slug};
use crafter_permissions::{Asker, ShellPolicy};
use crafter_schedule::{Due, Job as Planned, Missed, Schedule, Task, find};
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp, ToSpan, ZonedDateTime};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::blueprint::Blueprint;
use crate::lanes::Lanes;
use crate::sessions::{Job, Sessions, no_claude};
use crate::vault::Vault;

const STEWARD: &str = include_str!("steward.md");
/// What a session gets to read of a day, at most.
const MAX_TALK: usize = 24_000;
/// How old what the pages show of today may become.
const SHOW_AGAIN: SignedDuration = SignedDuration::from_mins(5);
const SHOWN_APPS: usize = 8;
const SHOWN_DAYS: i64 = 14;

/// These are never proposed as facts; the user can still add them.
const SENSITIVE: [&str; 22] = [
    "health",
    "illness",
    "disease",
    "diagnos",
    "medic",
    "doctor",
    "therap",
    "depress",
    "pregnan",
    "salary",
    "income",
    "debt",
    "bank",
    "loan",
    "passport",
    "password",
    "religio",
    "politic",
    "ethnic",
    "sexual",
    "address",
    "phone number",
];

struct Options {
    settings: PathBuf,
    /// An empty folder for the sessions.
    folder: PathBuf,
    sample: Duration,
    idle: Duration,
    private_apps: Vec<String>,
    keep_days: u32,
    propose_facts: bool,
    daily_runs: u32,
    daily_tokens: u64,
    longest: Duration,
    memory_limit: usize,
}

pub(crate) struct Daily {
    board: Arc<Board>,
    vault: Arc<Vault>,
    lanes: Arc<Lanes>,
    blueprint: Arc<Blueprint>,
    sessions: Option<Arc<Sessions>>,
    clock: Arc<dyn Clock>,
    schedule: Mutex<Schedule>,
    journal: Mutex<Journal>,
    paused: AtomicBool,
    options: Options,
    /// Jobs that go on.
    running: Mutex<HashSet<String>>,
    /// Reminders with a card in the chat.
    told: Mutex<HashMap<MessageId, String>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn list(lines: &[String]) -> String {
    lines.iter().map(|line| format!("- {line}\n")).collect()
}

/// What the user wrote in a conversation note, without the answers.
fn users_words(talk: &str) -> String {
    let mut own = false;
    let mut words = String::new();
    for line in talk.lines() {
        match line.strip_prefix("> ") {
            Some(said) if own => {
                words.push_str(said);
                words.push('\n');
            }
            Some(_) => {}
            None if line.starts_with("**") => own = line == "**You:**",
            None => {}
        }
    }
    words
}

fn plain(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// A line such as `FACT style: Prefers tea | "I prefer tea"`.
fn read_fact(line: &str) -> Option<(&str, &str, &str)> {
    let (section, rest) = line.trim().strip_prefix("FACT ")?.split_once(':')?;
    let (text, quote) = rest.split_once('|')?;
    Some((section.trim(), text.trim(), quote.trim().trim_matches('"')))
}

/// What it works with.
type Parts<'a> = (
    &'a Arc<Board>,
    &'a Arc<Vault>,
    &'a Arc<Lanes>,
    &'a Arc<Blueprint>,
);

impl Daily {
    /// Also returns what is wrong with the user's `schedule.toml`; only that is left out.
    pub(crate) fn new(
        settings: &Settings,
        paths: &Paths,
        (board, vault, lanes, blueprint): Parts<'_>,
        sessions: Option<Arc<Sessions>>,
        clock: Arc<dyn Clock>,
    ) -> Result<(Self, Option<CrafterError>)> {
        let limits = settings.limits();
        let now = clock.now().to_zoned_datetime(TimeZone::system());
        let file = paths.state.join("schedule.json");
        let users = std::fs::read_to_string(paths.config.join("schedule.toml")).unwrap_or_default();
        let (schedule, problem) = match Schedule::open(&users, file.clone(), &now) {
            Ok(schedule) => (schedule, None),
            Err(error) => (Schedule::open("", file, &now)?, Some(error)),
        };
        let steward = &settings.steward;
        let minutes = u64::from(steward.max_minutes_per_run);
        let daily = Self {
            board: board.clone(),
            vault: vault.clone(),
            lanes: lanes.clone(),
            blueprint: blueprint.clone(),
            sessions,
            clock,
            schedule: Mutex::new(schedule),
            journal: Mutex::new(Journal::new(
                paths.state.join("activity"),
                limits.journal_sample_seconds,
            )),
            paused: AtomicBool::new(settings.journal.paused),
            options: Options {
                settings: paths.settings(),
                folder: paths.state.join("steward"),
                sample: Duration::from_secs(limits.journal_sample_seconds.max(1)),
                idle: Duration::from_secs(settings.journal.idle_seconds),
                private_apps: settings.journal.private_apps.clone(),
                keep_days: settings.journal.raw_retention_days,
                propose_facts: settings.self_profile.propose_facts,
                daily_runs: steward.daily_runs,
                daily_tokens: steward.daily_tokens,
                longest: Duration::from_secs(minutes * 60),
                memory_limit: (limits.session_memory_cap_mb as usize) << 20,
            },
            running: Mutex::default(),
            told: Mutex::default(),
        };
        Ok((daily, problem))
    }

    fn now(&self) -> ZonedDateTime {
        self.clock.now().to_zoned_datetime(TimeZone::system())
    }

    /// Looks at the screen and the clock until Crafter ends.
    pub(crate) async fn watch(self: Arc<Self>, stop: CancellationToken) {
        let mut steps = tokio::time::interval(self.options.sample);
        steps.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut shown = self.now();
        loop {
            tokio::select! {
                () = stop.cancelled() => break,
                _ = steps.tick() => {}
            }
            let now = self.now();
            if !self.paused.load(Ordering::Acquire) {
                let seen = look();
                let is_there = seen.idle < self.options.idle;
                let program = seen.program.filter(|_| is_there);
                let app = program.map(|name| app_name(&name, &self.options.private_apps));
                self.noted(lock(&self.journal).look(&now, app));
            }
            self.tick(&now);
            if now.duration_since(&shown) >= SHOW_AGAIN {
                shown = now;
                self.publish();
            }
        }
        self.noted(lock(&self.journal).close(self.now().time_zone()));
    }

    fn noted(&self, done: std::io::Result<()>) {
        if let Err(error) = done {
            tracing::warn!(%error, "the journal could not be written");
        }
    }

    /// Begins what is due.
    pub(crate) fn tick(self: &Arc<Self>, now: &ZonedDateTime) {
        let due = lock(&self.schedule).due(now);
        let due = due.unwrap_or_else(|error| {
            tracing::warn!(%error, "the schedule could not be kept");
            Vec::new()
        });
        for due in due {
            match due {
                Due::Reminder(reminder) => {
                    let items = json!([
                        {"id": "done", "label": "Done", "icon": "check"},
                        {"id": "10", "label": "In 10 minutes", "icon": "clock"},
                        {"id": "60", "label": "In an hour", "icon": "clock"},
                        {"id": "tomorrow", "label": "Tomorrow", "icon": "clock"},
                    ]);
                    let text = format!("Reminder: {}", reminder.text);
                    self.board
                        .add(MessageKind::Text, json!({"agent": "herald", "text": text}));
                    let card = self.board.add(MessageKind::Chips, json!({"items": items}));
                    lock(&self.told).insert(card, reminder.id.clone());
                    let event = Event::ReminderDue {
                        id: reminder.id,
                        text: reminder.text,
                        due: reminder.due,
                    };
                    self.board.bus().publish(None, event);
                    self.publish();
                }
                Due::Job(job) => self.begin(job),
            }
        }
    }

    fn begin(self: &Arc<Self>, job: Planned) {
        // A job never runs twice at the same time.
        if lock(&self.running).insert(job.id.clone()) {
            let daily = self.clone();
            tokio::spawn(async move { daily.run(job).await });
        }
    }

    pub(crate) async fn run(self: Arc<Self>, job: Planned) {
        let now = self.now();
        let how = match self.work(&job, &now).await {
            Ok(how) => how,
            Err(error) => {
                tracing::warn!(job = job.id, %error, "a job failed");
                format!("failed: {error}")
            }
        };
        if let Err(error) = lock(&self.schedule).ended(&job.id, now.timestamp(), &how) {
            tracing::warn!(%error, "the end of a job was not kept");
        }
        lock(&self.running).remove(&job.id);
        self.publish();
        self.blueprint.publish();
    }

    fn memory(&self) -> Result<Arc<Memory>> {
        let memory = self.vault.memory();
        memory.ok_or_else(|| CrafterError::app("There is no vault to write to."))
    }

    async fn work(&self, job: &Planned, now: &ZonedDateTime) -> Result<String> {
        match &job.task {
            Task::Brief => self.brief(now).await,
            Task::Wrap => self.wrap(now).await,
            Task::Close => self.close_day(now).map(|()| "done".into()),
            Task::Review => self.review(now).await,
            Task::Triage => self.triage(now).await,
            Task::Purge => {
                lock(&self.journal).purge(now.date(), self.options.keep_days);
                Ok("done".into())
            }
            Task::Ask(wish) => {
                let text = self.ask(wish.clone(), now).await?;
                self.keep_brief(&job.name, &slug(&job.name), &text, now)?;
                Ok("done".into())
            }
        }
    }

    /// One answer of the Steward, within the limits of the day.
    pub(crate) async fn ask(&self, prompt: String, now: &ZonedDateTime) -> Result<String> {
        if self.lanes.is_gateway() {
            let why = "Your notes are kept from OmniRoute, so Steward does not work on that route.";
            return Err(CrafterError::app(why));
        }
        let Options {
            daily_runs,
            daily_tokens,
            ..
        } = self.options;
        if !lock(&self.schedule).may_spend(now, daily_runs, daily_tokens) {
            let why = "The background limit of today is used up. It goes on tomorrow.";
            return Err(CrafterError::app(why));
        }
        let sessions = self.sessions.as_ref().ok_or_else(no_claude)?;
        std::fs::create_dir_all(&self.options.folder)
            .map_err(|e| CrafterError::app("Steward has no folder to work in.").with_source(e))?;
        let pick = self.lanes.pick("steward");
        let job = Job {
            who: Asker {
                agent: AgentId("steward".into()),
                role: "steward".into(),
                run: None,
            },
            cwd: self.options.folder.clone(),
            folders: Vec::new(),
            scope: Some(Vec::new()),
            instructions: format!(
                "{STEWARD}\n## About the user\n\n{}",
                self.blueprint.persona("steward")
            ),
            prompt,
            tools: ["Read", "Grep", "Glob"].map(str::to_owned).to_vec(),
            shell: ShellPolicy::Off,
            model: pick.model,
            effort: pick.effort.applied,
            resume: None,
            request: None,
            keep_open: false,
            private: false,
            background: true,
            memory_limit: Some(self.options.memory_limit),
        };
        let (answer, tokens) = sessions.once(job, self.options.longest).await;
        lock(&self.schedule).spend(now, tokens)?;
        answer
    }

    /// The Steward's words, or why there are none.
    async fn words(&self, prompt: String, now: &ZonedDateTime) -> (String, String) {
        match self.ask(prompt, now).await {
            Ok(text) => (text.trim().to_owned(), "done".into()),
            Err(error) => (String::new(), format!("done, without Steward: {error}")),
        }
    }

    #[cfg(test)]
    pub(crate) fn spend(&self, now: &ZonedDateTime, tokens: u64) {
        lock(&self.schedule).spend(now, tokens).unwrap();
    }

    fn keep_brief(
        &self,
        title: &str,
        name: &str,
        text: &str,
        now: &ZonedDateTime,
    ) -> Result<String> {
        let memory = self.memory()?;
        let day = now.date();
        let summary: String = plain(text).chars().take(160).collect();
        let note = Note::new("brief", &format!("{title} {day}"), &summary)
            .with("status", "active")
            .with_body(text);
        let path = memory.path(&format!("09-Schedule/Briefs/{day}-{name}.md"));
        memory.save(&path, &note)?;
        Ok(path)
    }

    /// What today holds, without a model.
    fn today(&self, now: &ZonedDateTime) -> Vec<String> {
        let date = |at: Timestamp| at.to_zoned_datetime(now.time_zone().clone());
        let mut items = Vec::new();
        for reminder in lock(&self.schedule).reminders() {
            let due = date(reminder.due);
            if due.date() <= now.date() {
                items.push(format!("{} {}", due.strftime("%H:%M"), reminder.text));
            }
        }
        let mut cards = Fields::new();
        self.board.load(&mut cards);
        let cards = cards.get("messages").and_then(Value::as_array).cloned();
        let waits =
            |card: &&Value| matches!(card["status"].as_str(), Some("pending" | "needs-you"));
        let mut count = |n: usize, one: &str, many: &str| match n {
            0 => {}
            1 => items.push(one.into()),
            n => items.push(format!("{n} {many}")),
        };
        let waiting = cards.unwrap_or_default().iter().filter(waits).count();
        count(
            waiting,
            "1 question waits in the chat",
            "questions wait in the chat",
        );
        if let Some(memory) = self.vault.memory() {
            let proposals = crafter_self::items(&memory).len();
            count(
                proposals,
                "1 proposal waits in the Inbox",
                "proposals wait in the Inbox",
            );
            let captures = crafter_self::captures(&memory).len();
            count(
                captures,
                "1 quick note is not sorted yet",
                "quick notes are not sorted yet",
            );
        }
        items
    }

    /// How long each app was in front on a day, and all of them together.
    fn apps_on(
        &self,
        day: Date,
        now: &ZonedDateTime,
    ) -> (Vec<(String, SignedDuration)>, SignedDuration) {
        let apps = by_app(&lock(&self.journal).day(day, now.time_zone()));
        let active = apps.iter().map(|(_, took)| *took).sum();
        (apps, active)
    }

    /// A day in a few lines, without a model.
    fn day_lines(&self, day: Date, now: &ZonedDateTime) -> Vec<String> {
        let mut lines = Vec::new();
        let (apps, active) = self.apps_on(day, now);
        if active.as_mins() > 0 {
            let most: Vec<_> = apps.iter().take(2).map(|(app, _)| app.as_str()).collect();
            lines.push(format!(
                "{} active · most in {}",
                length(active),
                most.join(" and ")
            ));
        }
        let runs = self.runs_on(day, now);
        if !runs.is_empty() {
            let done = runs.iter().filter(|run| run.outcome == "done").count();
            lines.push(format!("{done} of {} runs finished", runs.len()));
        }
        lines
    }

    fn runs_on(&self, day: Date, now: &ZonedDateTime) -> Vec<crafter_self::Past> {
        let zone = now.time_zone();
        let mut runs = self.blueprint.habits.all();
        runs.retain(|run| run.at.to_zoned_datetime(zone.clone()).date() == day);
        runs
    }

    async fn brief(&self, now: &ZonedDateTime) -> Result<String> {
        let items = self.today(now);
        let yesterday = now
            .date()
            .yesterday()
            .map_err(|e| CrafterError::app(e.to_string()))?;
        let before = self.day_lines(yesterday, now);
        let prompt = format!(
            "Write the morning brief of {}: two to four sentences on what matters today.\n\n\
             Today:\n{}\nYesterday:\n{}\n{}",
            now.strftime("%A, %d %B"),
            list(&items),
            list(&before),
            self.blueprint.last_day()
        );
        let (words, how) = self.words(prompt, now).await;
        let text = format!(
            "{words}\n\n## Today\n\n{}\n## Yesterday\n\n{}",
            if items.is_empty() {
                "- Nothing is planned.\n".to_owned()
            } else {
                list(&items)
            },
            list(&before)
        );
        self.keep_brief("Morning brief", "morning", text.trim(), now)?;
        Ok(how)
    }

    /// Sums up the day's conversation, and proposes what the user said about themself.
    async fn wrap(&self, now: &ZonedDateTime) -> Result<String> {
        let memory = self.memory()?;
        let path = Exchange::path(now.timestamp(), now.time_zone());
        let talk = memory
            .read(&memory.path(&path))
            .map_or(String::new(), |note| note.body);
        let lines = self.day_lines(now.date(), now);
        if talk.is_empty() && lines.is_empty() {
            return Ok("nothing to sum up".into());
        }
        let start = talk.ceil_char_boundary(talk.len().saturating_sub(MAX_TALK));
        let facts = if self.options.propose_facts {
            "\n\nThen, only if the user said something lasting about themself (what they like, \
             work on or do regularly), one line for each, at most three, exactly like this:\n\
             FACT style: Prefers short answers | \"the words of the user\"\n\
             Sections: profile, style, routines, setup. Only from what stands under \"You\". \
             Nothing about health, money, beliefs or other people."
        } else {
            ""
        };
        let prompt = format!(
            "Sum up this day in two to five sentences: what was done and what is still open.\
             {facts}\n\nThe day:\n{}\nThe conversation with the assistant:\n\n{}",
            list(&lines),
            &talk[start..]
        );
        let (words, how) = self.words(prompt, now).await;
        let is_fact = |line: &&str| line.trim_start().starts_with("FACT ");
        let story: Vec<_> = words.lines().filter(|line| !is_fact(line)).collect();
        let story = story.join("\n").trim().to_owned();
        if !story.is_empty() {
            let kept = std::fs::write(&self.blueprint.last_day, format!("{}\n{story}", now.date()));
            self.noted(kept);
        }
        if self.options.propose_facts {
            let said = users_words(&talk);
            for (section, text, quote) in words.lines().filter_map(read_fact).take(3) {
                self.propose(&memory, section, text, quote, &said)?;
            }
        }
        self.close_day(now)?;
        Ok(how)
    }

    pub(crate) fn propose(
        &self,
        memory: &Memory,
        section: &str,
        text: &str,
        quote: &str,
        said: &str,
    ) -> Result<()> {
        let lower = text.to_lowercase();
        if SENSITIVE.iter().any(|word| lower.contains(word)) {
            return Ok(());
        }
        let is_quoted = !quote.is_empty() && plain(said).contains(&plain(quote));
        let own = is_quoted && origin(text, quote) != Origin::Elsewhere;
        let reason = (!own).then_some("The words are not in what you wrote that day.");
        let why = format!("You wrote: \"{quote}\"");
        let done = crafter_self::propose_fact(memory, section, text, &why, reason);
        if let Err(error) = done {
            tracing::warn!(%error, "a fact was not proposed");
        }
        Ok(())
    }

    /// The journal note of a day. After midnight it is still about the day before.
    pub(crate) fn close_day(&self, now: &ZonedDateTime) -> Result<()> {
        let memory = self.memory()?;
        let day = match now.date().yesterday() {
            Ok(yesterday) if now.hour() < 12 => yesterday,
            _ => now.date(),
        };
        let (apps, active) = self.apps_on(day, now);
        let runs = self.runs_on(day, now);
        let touched = touched(&memory, day, now);
        let mut body = String::new();
        let mut part = |title: &str, lines: Vec<String>| {
            if !lines.is_empty() {
                body.push_str(&format!("## {title}\n\n{}\n", list(&lines)));
            }
        };
        let story = std::fs::read_to_string(&self.blueprint.last_day).unwrap_or_default();
        if let Some(story) = story.strip_prefix(&format!("{day}\n")) {
            part(
                "Summary (written by Crafter)",
                vec![story.replace('\n', " ")],
            );
        }
        let long = apps.iter().filter(|(_, took)| took.as_mins() > 0);
        let long = long
            .take(SHOWN_APPS)
            .map(|(app, took)| format!("{app}: {}", length(*took)));
        part("Time by app", long.collect());
        let run = |run: &crafter_self::Past| {
            let playbook = run.playbook.as_ref().map(|name| format!(", from {name}"));
            format!(
                "{} in {}: {}{}",
                run.run,
                run.project,
                run.outcome,
                playbook.unwrap_or_default()
            )
        };
        part("Work", runs.iter().map(run).collect());
        part("Notes touched", touched);
        let talk = memory.path(&format!(
            "07-Conversations/{}",
            day.strftime("%Y/%m/%Y-%m-%d")
        ));
        if memory.vault().join(format!("{talk}.md")).is_file() {
            part("Conversations", vec![format!("[[{talk}]]")]);
        }
        if body.is_empty() {
            return Ok(());
        }
        let summary = format!("{} active, {} runs", length(active), runs.len());
        let note = Note::new("journal", &format!("{day}"), &summary)
            .with("status", "active")
            .with_body(body);
        let path = journal_path(&memory, day);
        memory.save(&path, &note).map(drop)
    }

    async fn review(&self, now: &ZonedDateTime) -> Result<String> {
        let memory = self.memory()?;
        let rows = self.insights(now);
        let mut body = String::new();
        let mut group = "";
        for row in &rows {
            let field = |name: &str| row[name].as_str().unwrap_or_default();
            if field("group") != group {
                group = field("group");
                body.push_str(&format!("\n## {group}\n\n"));
            }
            body.push_str(&format!("- {}: {}\n", field("text"), field("note")));
        }
        let prompt = format!(
            "Write \"What I noticed this week\": three to six sentences on how the week went and \
             one idea that would make the next one easier.\n\n{body}"
        );
        let (words, how) = self.words(prompt, now).await;
        let week = now.strftime("%G-W%V").to_string();
        let note = Note::new("weekly", &format!("Week {week}"), "How the week went.")
            .with("status", "active")
            .with_body(format!("## What I noticed this week\n\n{words}\n{body}"));
        memory.save(&memory.path(&format!("06-Journal/Weekly/{week}.md")), &note)?;
        Ok(how)
    }

    async fn triage(&self, now: &ZonedDateTime) -> Result<String> {
        let captures = crafter_self::captures(&*self.memory()?);
        if captures.is_empty() {
            return Ok("nothing to sort".into());
        }
        let lines: Vec<_> = captures.iter().map(|one| one.text.clone()).collect();
        let prompt = format!(
            "Group these quick notes and say in a few words where each belongs, such as a \
             project, a reminder or a task for the hive.\n\n{}",
            list(&lines)
        );
        let text = self.ask(prompt, now).await?;
        self.keep_brief("Inbox triage", "triage", &text, now)?;
        Ok("done".into())
    }

    /// Rows with `share` in percent of the largest of their group.
    fn insights(&self, now: &ZonedDateTime) -> Vec<Value> {
        let mut rows = Vec::new();
        let mut add = |group: &str, all: Vec<(String, String, i64)>| {
            let most = all
                .iter()
                .map(|(_, _, size)| *size)
                .max()
                .unwrap_or(0)
                .max(1);
            for (text, note, size) in all {
                rows.push(json!({"group": group, "text": text, "note": note,
                    "share": size * 100 / most}));
            }
        };
        let days = (0..7).filter_map(|back: i64| now.date().checked_sub(back.days()).ok());
        let spans: Vec<_> = {
            let journal = lock(&self.journal);
            days.flat_map(|day| journal.day(day, now.time_zone()))
                .collect()
        };
        let apps = by_app(&spans)
            .into_iter()
            .filter(|(_, took)| took.as_mins() > 0);
        let apps = apps
            .take(SHOWN_APPS)
            .map(|(app, took)| (app, length(took), took.as_mins()));
        add("Time by app, last 7 days", apps.collect());

        let week = now.timestamp() - SignedDuration::from_hours(7 * 24);
        let mut runs = self.blueprint.habits.all();
        runs.retain(|run| run.at >= week);
        let mut projects: Vec<(String, i64, i64)> = Vec::new();
        for run in &runs {
            let done = i64::from(run.outcome == "done");
            match projects.iter_mut().find(|(name, ..)| *name == run.project) {
                Some((_, all, ended)) => (*all, *ended) = (*all + 1, *ended + done),
                None => projects.push((run.project.clone(), 1, done)),
            }
        }
        let projects = projects.into_iter();
        let projects =
            projects.map(|(name, all, done)| (name, format!("{done} of {all} runs done"), all));
        add("Projects, last 7 days", projects.collect());

        let (used, tokens) = lock(&self.schedule).spent(now);
        let part = |used: u64, of: u64| {
            i64::try_from(used * 100 / of.max(1))
                .unwrap_or(100)
                .min(100)
        };
        let Options {
            daily_runs,
            daily_tokens,
            ..
        } = self.options;
        let hive: u64 = runs.iter().map(|run| run.tokens).sum();
        for (text, note, share) in [
            (
                "Background sessions today",
                format!("{used} of {daily_runs}"),
                part(used.into(), daily_runs.into()),
            ),
            (
                "Background tokens today",
                format!("{tokens} of {daily_tokens} (estimated)"),
                part(tokens, daily_tokens),
            ),
            (
                "Tokens of the hive, last 7 days",
                format!("{hive} (estimated)"),
                0,
            ),
        ] {
            rows.push(json!({"group": "Use", "text": text, "note": note, "share": share}));
        }
        rows
    }

    /// A button of the Schedule page. `None` if `id` is not from here.
    pub(crate) fn act(self: &Arc<Self>, id: &str, action: &str) -> Option<Result<()>> {
        let told = lock(&self.told).get(&MessageId::from(id)).cloned();
        if let Some(reminder) = told {
            let done = self.settle(&reminder, action);
            if done.is_ok() {
                let card = MessageId::from(id);
                lock(&self.told).remove(&card);
                self.board.remove(&card);
            }
            return Some(done);
        }
        if let Some(reminder) = id.strip_prefix("reminder:") {
            return Some(self.settle(reminder, action));
        }
        Some(self.steer(id.strip_prefix("job:")?, action))
    }

    fn steer(self: &Arc<Self>, id: &str, action: &str) -> Result<()> {
        match action {
            "on" | "off" => lock(&self.schedule).switch(id, action == "on", &self.now())?,
            "remove" => lock(&self.schedule).remove(id)?,
            _ => {
                let job = {
                    let schedule = lock(&self.schedule);
                    schedule.jobs().iter().find(|job| job.id == id).cloned()
                };
                self.begin(job.ok_or_else(|| CrafterError::app("There is no such job."))?);
            }
        }
        self.publish();
        Ok(())
    }

    fn settle(&self, reminder: &str, action: &str) -> Result<()> {
        let now = self.now();
        let later = match action {
            "10" => now.checked_add(10.minutes()),
            "60" => now.checked_add(1.hour()),
            "tomorrow" => now.checked_add(1.day()),
            _ => {
                lock(&self.schedule).settle(reminder, None)?;
                self.publish();
                return Ok(());
            }
        };
        let later = later.map_err(|e| CrafterError::app(e.to_string()))?;
        lock(&self.schedule).settle(reminder, Some(later.timestamp()))?;
        self.publish();
        Ok(())
    }

    /// From a sentence with a time in it. Returns what was understood.
    pub(crate) fn remind(&self, text: &str) -> Result<String> {
        let now = self.now();
        let (due, what) = find(text, &now).ok_or_else(|| {
            CrafterError::app(
                "Say when, such as \"tomorrow at 9:00 call home\" or \"in 20 minutes\".",
            )
        })?;
        if what.is_empty() {
            return Err(CrafterError::app("Say also what to remind you of."));
        }
        lock(&self.schedule).remind(&what, due.timestamp())?;
        self.publish();
        Ok(format!(
            "I will remind you {}: {what}",
            due.strftime("on %A, %d %B at %H:%M")
        ))
    }

    pub(crate) fn add_job(&self, ask: &str, at: &str, days: &[String]) -> Result<()> {
        let ask = ask.trim();
        if ask.is_empty() {
            return Err(CrafterError::app("Write what should be prepared."));
        }
        let name: String = ask.chars().take(60).collect();
        let job = Planned {
            id: format!("own-{}", self.clock.now().as_millisecond()),
            name,
            task: Task::Ask(ask.into()),
            at: Some(at.trim().into()),
            days: days.to_vec(),
            every_minutes: None,
            missed: Missed::Soon,
            on: true,
        };
        lock(&self.schedule).add(job, &self.now())?;
        self.publish();
        Ok(())
    }

    pub(crate) fn pause(&self, on: bool) -> Result<()> {
        set_setting(&self.options.settings, ["journal", "paused"], on)?;
        self.paused.store(on, Ordering::Release);
        if on {
            self.noted(lock(&self.journal).close(self.now().time_zone()));
        }
        self.publish();
        Ok(())
    }

    /// The text of today's brief. Without one yet, what is known now.
    pub(crate) fn show_brief(&self) -> String {
        let now = self.now();
        match self.brief_note(&now) {
            Some((_, note)) => note.body.trim().to_owned(),
            None => match self.today(&now).as_slice() {
                [] => "There is no brief today, and nothing is planned.".into(),
                items => format!(
                    "There is no brief yet today. What I know:\n\n{}",
                    list(items)
                ),
            },
        }
    }

    fn brief_note(&self, now: &ZonedDateTime) -> Option<(String, Note)> {
        let memory = self.vault.memory()?;
        let path = memory.path(&format!("09-Schedule/Briefs/{}-morning.md", now.date()));
        let note = memory.read(&path).ok()?;
        Some((path, note))
    }

    /// Sends the lists of the pages, and repeats the jobs as a note.
    pub(crate) fn publish(&self) {
        let now = self.now();
        let moment = |at: &ZonedDateTime| {
            let days = now
                .date()
                .until(at.date())
                .map_or(0, |span| span.get_days());
            let day = match days {
                0 => "Today".to_owned(),
                1 => "Tomorrow".to_owned(),
                -1 => "Yesterday".to_owned(),
                2..=6 => at.strftime("%A").to_string(),
                _ => at.strftime("%d %b").to_string(),
            };
            format!("{day} {}", at.strftime("%H:%M"))
        };
        let zoned = |at: Timestamp| at.to_zoned_datetime(now.time_zone().clone());
        let mut rows = Vec::new();
        let mut lines = vec!["## Jobs\n".to_owned()];
        {
            let schedule = lock(&self.schedule);
            let running = lock(&self.running);
            for job in schedule.jobs() {
                let next = schedule
                    .next(job, &now)
                    .map_or("Off".into(), |next| moment(&next));
                let last = match schedule.last(&job.id) {
                    _ if running.contains(&job.id) => "Running now".to_owned(),
                    Some((at, how)) => format!("{} · {how}", moment(&zoned(*at))),
                    None => "Never".into(),
                };
                lines.push(format!(
                    "- {} ({}): next {next}, last {last}",
                    job.name,
                    job.when()
                ));
                let by = if matches!(job.task, Task::Close | Task::Purge) {
                    "Crafter"
                } else {
                    "Steward"
                };
                rows.push(
                    json!({"id": format!("job:{}", job.id), "kind": "cron", "name": job.name,
                    "when": job.when(), "next": next, "last": last, "runsAs": by, "on": job.on,
                    "own": schedule.is_own(&job.id)}),
                );
            }
            lines.push("\n## Reminders\n".into());
            for reminder in schedule.reminders() {
                let next = moment(&zoned(reminder.due));
                lines.push(format!("- {next}: {}", reminder.text));
                rows.push(
                    json!({"id": format!("reminder:{}", reminder.id), "kind": "reminder",
                    "name": reminder.text, "next": next}),
                );
            }
        }
        let mut brief = json!({"note": "", "items": []});
        let mut days = Vec::new();
        if let Some(memory) = self.vault.memory() {
            let note = Note::new(
                "schedule",
                "Jobs and reminders",
                "What Crafter does at a time.",
            )
            .with("status", "active")
            .with_body(lines.join("\n"));
            if let Err(error) = memory.save(&memory.path("09-Schedule/jobs.md"), &note) {
                tracing::warn!(%error, "the jobs were not repeated in the vault");
            }
            for back in 0..SHOWN_DAYS {
                let Ok(day) = now.date().checked_sub(back.days()) else {
                    break;
                };
                let path = journal_path(&memory, day);
                if let Ok(note) = memory.read(&path) {
                    let name = day.strftime("%A, %d %B").to_string();
                    days.push(json!({"id": path, "text": name, "note": note.text("summary")}));
                }
            }
        }
        if let Some((path, note)) = self.brief_note(&now) {
            let items = note.section("Today").unwrap_or_default().lines();
            let items: Vec<_> = items.filter_map(|line| line.strip_prefix("- ")).collect();
            brief = json!({"id": path, "note": "Morning brief", "items": items});
        }
        let yesterday = now.date().yesterday();
        let yesterday = yesterday.map_or(Vec::new(), |day| self.day_lines(day, &now));
        let (apps, _) = self.apps_on(now.date(), &now);
        let most = apps.first().map_or(1, |(_, took)| took.as_secs().max(1));
        let apps = apps
            .iter()
            .filter(|(_, took)| took.as_mins() > 0)
            .take(SHOWN_APPS);
        let today: Vec<_> = apps
            .map(|(app, took)| {
                json!({"text": app, "note": length(*took), "share": took.as_secs() * 100 / most})
            })
            .collect();
        let bus = self.board.bus();
        bus.publish(
            None,
            Event::StateLoad(fields(json!({
                "schedule": rows, "brief": brief, "yesterday": yesterday, "today": today,
                "days": days, "insights": self.insights(&now),
            }))),
        );
        let paused = self.paused.load(Ordering::Acquire);
        bus.publish(
            None,
            Event::JournalStatus(fields(json!({"paused": paused}))),
        );
    }
}

fn journal_path(memory: &Memory, day: Date) -> String {
    memory.path(&format!("06-Journal/{}.md", day.strftime("%Y/%m/%Y-%m-%d")))
}

/// How many notes changed on a day, by their top folder. Crafter's own folder is left out.
fn touched(memory: &Memory, day: Date, now: &ZonedDateTime) -> Vec<String> {
    let own = memory.path("");
    let own = own.trim_end_matches('/');
    let mut counts = std::collections::BTreeMap::<String, u32>::new();
    let mut open = vec![(memory.vault().to_owned(), String::new())];
    while let Some((folder, top)) = open.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(about) = entry.metadata() else {
                continue;
            };
            if name.starts_with('.') || about.is_symlink() {
                continue;
            }
            if about.is_dir() {
                if top.is_empty() && name == own {
                    continue;
                }
                let top = if top.is_empty() { name } else { top.clone() };
                open.push((entry.path(), top));
            } else if name.ends_with(".md") {
                let changed = about
                    .modified()
                    .ok()
                    .and_then(|at| Timestamp::try_from(at).ok());
                let zone = now.time_zone().clone();
                if changed.is_some_and(|at| at.to_zoned_datetime(zone).date() == day) {
                    let top = if top.is_empty() { "(top)" } else { &top };
                    *counts.entry(top.into()).or_default() += 1;
                }
            }
        }
    }
    counts
        .into_iter()
        .map(|(folder, n)| format!("{folder}: {n}"))
        .collect()
}
