//! Which jobs and reminders there are, and what is due.

use std::collections::BTreeMap;
use std::path::PathBuf;

use crafter_core::{CrafterError, Result};
use jiff::civil::Time;
use jiff::{SignedDuration, Timestamp, ToSpan, ZonedDateTime};
use serde::{Deserialize, Serialize};
use ulid::Ulid;

use crate::when::weekday;

const OWN: &str = include_str!("jobs.toml");
/// Later than this counts as missed.
const LATE: SignedDuration = SignedDuration::from_mins(10);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Task {
    Brief,
    Triage,
    Wrap,
    Close,
    Review,
    Purge,
    /// A wish of the user, for the Steward.
    Ask(String),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Missed {
    #[default]
    Skip,
    Soon,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Job {
    pub id: String,
    pub name: String,
    pub task: Task,
    #[serde(default)]
    pub at: Option<String>,
    #[serde(default)]
    pub days: Vec<String>,
    #[serde(default)]
    pub every_minutes: Option<u32>,
    #[serde(default)]
    pub missed: Missed,
    #[serde(default = "yes")]
    pub on: bool,
}

impl Job {
    fn problem(&self) -> Option<String> {
        let day = self.days.iter().find(|day| weekday(day).is_none());
        if let Some(day) = day {
            return Some(format!("{}: {day} is not a day.", self.id));
        }
        match (&self.at, self.every_minutes) {
            (Some(at), None) if at.parse::<Time>().is_ok() => None,
            (None, Some(1..)) => None,
            _ => Some(format!(
                "{} needs at = \"08:00\" or every_minutes.",
                self.id
            )),
        }
    }

    /// The first time after `last`.
    pub fn next(&self, last: &ZonedDateTime) -> Option<ZonedDateTime> {
        if let Some(minutes) = self.every_minutes {
            return last.checked_add(i64::from(minutes).minutes()).ok();
        }
        let at: Time = self.at.as_ref()?.parse().ok()?;
        let days: Vec<_> = self.days.iter().filter_map(|day| weekday(day)).collect();
        (0..=7)
            .filter_map(|ahead: i64| {
                last.checked_add(ahead.days())
                    .ok()?
                    .with()
                    .time(at)
                    .build()
                    .ok()
            })
            .find(|then| then > last && (days.is_empty() || days.contains(&then.weekday())))
    }

    /// For the user, such as "Mon Tue 08:00".
    pub fn when(&self) -> String {
        if let Some(minutes) = self.every_minutes {
            return format!("Every {minutes} min");
        }
        let at = self.at.clone().unwrap_or_default();
        let days: Vec<_> = self.days.iter().map(|day| day.to_lowercase()).collect();
        match days
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .as_slice()
        {
            [] => format!("Daily {at}"),
            ["mon", "tue", "wed", "thu", "fri"] => format!("Weekdays {at}"),
            days => format!("{} {at}", days.join(", ")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reminder {
    pub id: String,
    pub text: String,
    pub due: Timestamp,
    /// The user was told, and has not said "done" yet.
    #[serde(default)]
    pub told: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Due {
    Job(Job),
    Reminder(Reminder),
}

/// What Crafter remembers over a restart.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    /// Until when each job is taken care of.
    seen: BTreeMap<String, Timestamp>,
    /// How each job ended the last time.
    last: BTreeMap<String, (Timestamp, String)>,
    switches: BTreeMap<String, bool>,
    /// Jobs the user made in the window.
    own: Vec<Job>,
    reminders: Vec<Reminder>,
    /// The day, and the background sessions and tokens on it.
    spent: (String, u32, u64),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    job: Vec<Job>,
}

pub struct Schedule {
    jobs: Vec<Job>,
    state: State,
    file: PathBuf,
}

impl Schedule {
    /// `users` is the text of `schedule.toml`. Jobs that are new begin to count now.
    pub fn open(users: &str, file: PathBuf, now: &ZonedDateTime) -> Result<Self> {
        let read = |text: &str| {
            let read = toml_edit::de::from_str::<File>(text);
            let wrong = |why: &str| CrafterError::app(format!("schedule.toml is not right: {why}"));
            let jobs = read.map_err(|e| wrong(e.message()))?.job;
            match jobs.iter().find_map(Job::problem) {
                Some(problem) => Err(wrong(&problem)),
                None => Ok(jobs),
            }
        };
        let state = std::fs::read_to_string(&file).ok();
        let state: Option<State> = state.and_then(|text| serde_json::from_str(&text).ok());
        let state = state.unwrap_or_default();
        let mut jobs = read(OWN)?;
        for job in read(users)?.into_iter().chain(state.own.iter().cloned()) {
            match jobs.iter_mut().find(|known| known.id == job.id) {
                Some(known) => *known = job,
                None => jobs.push(job),
            }
        }
        for job in &mut jobs {
            if let Some(on) = state.switches.get(&job.id) {
                job.on = *on;
            }
        }
        let mut schedule = Self { jobs, state, file };
        for job in &schedule.jobs {
            schedule
                .state
                .seen
                .entry(job.id.clone())
                .or_insert(now.timestamp());
        }
        schedule.keep()?;
        Ok(schedule)
    }

    fn keep(&self) -> Result<()> {
        let written = serde_json::to_vec(&self.state).map_err(std::io::Error::other);
        let written = written.and_then(|text| std::fs::write(&self.file, text));
        written.map_err(|e| CrafterError::app("The schedule could not be saved.").with_source(e))
    }

    pub fn jobs(&self) -> &[Job] {
        &self.jobs
    }

    pub fn reminders(&self) -> &[Reminder] {
        &self.state.reminders
    }

    /// When it ran last, and how that went.
    pub fn last(&self, job: &str) -> Option<&(Timestamp, String)> {
        self.state.last.get(job)
    }

    pub fn next(&self, job: &Job, now: &ZonedDateTime) -> Option<ZonedDateTime> {
        job.next(now).filter(|_| job.on)
    }

    /// What is to be done now. Each thing is told once.
    pub fn due(&mut self, now: &ZonedDateTime) -> Result<Vec<Due>> {
        let mut due = Vec::new();
        for job in self.jobs.iter().filter(|job| job.on) {
            let Some(seen) = self.state.seen.get_mut(&job.id) else {
                continue;
            };
            let Some(first) = job.next(&seen.to_zoned_datetime(now.time_zone().clone())) else {
                continue;
            };
            if first > *now {
                continue;
            }
            // Only the newest time counts if more than one was missed.
            let mut newest = first;
            while let Some(next) = job.next(&newest).filter(|next| next <= now) {
                newest = next;
            }
            *seen = now.timestamp();
            let late = now.timestamp().duration_since(newest.timestamp()) > LATE;
            if !late || job.missed == Missed::Soon {
                due.push(Due::Job(job.clone()));
            }
        }
        for reminder in &mut self.state.reminders {
            if !reminder.told && reminder.due <= now.timestamp() {
                reminder.told = true;
                due.push(Due::Reminder(reminder.clone()));
            }
        }
        if !due.is_empty() {
            self.keep()?;
        }
        Ok(due)
    }

    pub fn ended(&mut self, job: &str, at: Timestamp, how: &str) -> Result<()> {
        self.state.last.insert(job.into(), (at, how.into()));
        self.keep()
    }

    pub fn switch(&mut self, job: &str, on: bool, now: &ZonedDateTime) -> Result<()> {
        let found = self.jobs.iter_mut().find(|known| known.id == job);
        found
            .ok_or_else(|| CrafterError::app("There is no such job."))?
            .on = on;
        self.state.switches.insert(job.into(), on);
        // What it missed while it was off stays missed.
        self.state.seen.insert(job.into(), now.timestamp());
        self.keep()
    }

    /// A job of the user, for the Steward.
    pub fn add(&mut self, job: Job, now: &ZonedDateTime) -> Result<()> {
        if let Some(problem) = job.problem() {
            return Err(CrafterError::app(problem));
        }
        self.state.seen.insert(job.id.clone(), now.timestamp());
        self.state.own.push(job.clone());
        self.jobs.push(job);
        self.keep()
    }

    /// Only jobs that the user made in the window.
    pub fn remove(&mut self, job: &str) -> Result<()> {
        if !self.state.own.iter().any(|own| own.id == job) {
            return Err(CrafterError::app("This job can only be switched off."));
        }
        self.state.own.retain(|own| own.id != job);
        self.jobs.retain(|known| known.id != job);
        self.keep()
    }

    pub fn is_own(&self, job: &str) -> bool {
        self.state.own.iter().any(|own| own.id == job)
    }

    pub fn remind(&mut self, text: &str, due: Timestamp) -> Result<Reminder> {
        let reminder = Reminder {
            id: Ulid::generate().to_string(),
            text: text.into(),
            due,
            told: false,
        };
        self.state.reminders.push(reminder.clone());
        self.state.reminders.sort_by_key(|reminder| reminder.due);
        self.keep()?;
        Ok(reminder)
    }

    /// `later` moves it, otherwise it is done.
    pub fn settle(&mut self, reminder: &str, later: Option<Timestamp>) -> Result<()> {
        match later {
            Some(due) => {
                let reminders = self.state.reminders.iter_mut();
                for reminder in reminders.filter(|known| known.id == reminder) {
                    (reminder.due, reminder.told) = (due, false);
                }
            }
            None => self.state.reminders.retain(|known| known.id != reminder),
        }
        self.keep()
    }

    /// Whether another background session fits in today's limits.
    pub fn may_spend(&self, now: &ZonedDateTime, runs: u32, tokens: u64) -> bool {
        let (day, used_runs, used_tokens) = &self.state.spent;
        *day != now.date().to_string() || (*used_runs < runs && *used_tokens < tokens)
    }

    pub fn spend(&mut self, now: &ZonedDateTime, tokens: u64) -> Result<()> {
        let today = now.date().to_string();
        if self.state.spent.0 != today {
            self.state.spent = (today, 0, 0);
        }
        self.state.spent.1 += 1;
        self.state.spent.2 += tokens;
        self.keep()
    }

    /// Background sessions and tokens of today.
    pub fn spent(&self, now: &ZonedDateTime) -> (u32, u64) {
        match &self.state.spent {
            (day, runs, tokens) if *day == now.date().to_string() => (*runs, *tokens),
            _ => (0, 0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> ZonedDateTime {
        format!("2026-12-{text}[Asia/Karachi]").parse().unwrap()
    }

    fn ids(due: &[Due]) -> Vec<&str> {
        let id = |due: &Due| match due {
            Due::Job(job) => job.id.clone().leak() as &str,
            Due::Reminder(reminder) => reminder.text.clone().leak(),
        };
        due.iter().map(id).collect()
    }

    #[test]
    fn jobs_are_due_once_and_missed_ones_follow_their_rule() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("schedule.json");
        let open = |now: &ZonedDateTime| Schedule::open("", file.clone(), now).unwrap();
        // A thursday.
        let mut one = open(&at("24T07:00"));
        assert!(one.due(&at("24T07:59")).unwrap().is_empty());
        assert_eq!(ids(&one.due(&at("24T08:00")).unwrap()), ["brief"]);
        assert!(one.due(&at("24T08:01")).unwrap().is_empty());
        // Closed over the weekend: the brief comes once, the evening wrap not at all.
        let mut two = open(&at("28T10:00"));
        assert_eq!(
            ids(&two.due(&at("28T10:00")).unwrap()),
            ["brief", "close", "review", "purge"]
        );
        two.switch("purge", false, &at("28T10:00")).unwrap();
        let mut three = open(&at("28T13:30"));
        assert!(three.due(&at("28T13:30")).unwrap().is_empty());
        assert_eq!(three.jobs()[0].when(), "Weekdays 08:00");
        assert!(three.remove("brief").is_err());
    }

    #[test]
    fn reminders_come_once_and_can_wait() {
        let dir = tempfile::tempdir().unwrap();
        let now = at("24T07:00");
        let mut schedule = Schedule::open("", dir.path().join("s.json"), &now).unwrap();
        let due = at("24T07:10").timestamp();
        let id = schedule.remind("Tea", due).unwrap().id;
        assert!(schedule.due(&at("24T07:09")).unwrap().is_empty());
        assert_eq!(ids(&schedule.due(&at("24T07:10")).unwrap()), ["Tea"]);
        assert!(schedule.due(&at("24T07:11")).unwrap().is_empty());
        schedule
            .settle(&id, Some(at("24T07:20").timestamp()))
            .unwrap();
        assert_eq!(ids(&schedule.due(&at("24T07:20")).unwrap()), ["Tea"]);
        schedule.settle(&id, None).unwrap();
        assert!(schedule.reminders().is_empty());
    }

    #[test]
    fn budgets_and_files_with_mistakes() {
        let dir = tempfile::tempdir().unwrap();
        let (now, file) = (at("24T07:00"), dir.path().join("s.json"));
        let mut schedule = Schedule::open("", file.clone(), &now).unwrap();
        schedule.spend(&now, 40).unwrap();
        assert!(schedule.may_spend(&now, 2, 50));
        assert!(!schedule.may_spend(&now, 1, 50) && !schedule.may_spend(&now, 2, 40));
        assert!(schedule.may_spend(&at("25T00:01"), 1, 50));
        let job = "[[job]]\nid = \"x\"\nname = \"X\"\n";
        for wrong in [
            "task = \"brief\"",
            "task = \"brief\"\nat = \"25:00\"",
            "task = \"brief\"\nat = \"08:00\"\ndays = [\"someday\"]",
        ] {
            assert!(
                Schedule::open(&format!("{job}{wrong}"), file.clone(), &now).is_err(),
                "{wrong}"
            );
        }
        let text = format!(
            "{job}at = \"17:00\"\ndays = [\"fri\"]\ntask = {{ ask = \"Prepare a status note\" }}"
        );
        let own = Schedule::open(&text, file, &now).unwrap();
        assert_eq!(
            own.jobs().last().unwrap().task,
            Task::Ask("Prepare a status note".into())
        );
    }
}
