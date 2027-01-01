//! What was done before, to notice what comes back (build spec, section 16.4). The words of a
//! request are kept only as numbers, and nothing of what an agent wrote or read.

use std::collections::BTreeSet;
use std::io::{self, Write};
use std::path::PathBuf;

use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};

const DAYS: i64 = 30;
/// How much two requests have to have in common, in percent.
const ALIKE: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Past {
    pub at: Timestamp,
    pub run: String,
    pub project: String,
    pub shape: String,
    pub words: BTreeSet<u32>,
    pub roles: Vec<String>,
    pub tools: Vec<String>,
    /// `done`, `failed` or `cancelled`.
    pub outcome: String,
    pub seconds: u64,
    pub tokens: u64,
    pub playbook: Option<String>,
}

/// The words that say what a request is about, as numbers.
pub fn keywords(text: &str) -> BTreeSet<u32> {
    let text = text.to_lowercase();
    let words = text.split(|c: char| !c.is_alphanumeric());
    let hash = |word: &str| {
        let bytes = word.bytes();
        bytes.fold(0x811c_9dc5_u32, |hash, byte| {
            (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
        })
    };
    words
        .filter(|word| word.chars().count() > 3)
        .map(hash)
        .collect()
}

/// One line for each run.
pub struct Habits {
    file: PathBuf,
}

impl Habits {
    pub fn new(file: PathBuf) -> Self {
        Self { file }
    }

    pub fn record(&self, past: &Past) -> io::Result<()> {
        let options = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.file);
        options?.write_all(format!("{}\n", serde_json::to_string(past)?).as_bytes())
    }

    pub fn all(&self) -> Vec<Past> {
        let text = std::fs::read_to_string(&self.file).unwrap_or_default();
        text.lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }
}

/// The earlier runs like the last one, if there are now enough for a playbook.
pub fn recurring(all: &[Past], min: usize) -> Option<Vec<&Past>> {
    let last = all
        .last()
        .filter(|last| last.outcome == "done" && last.playbook.is_none())?;
    let oldest = last.at - SignedDuration::from_hours(DAYS * 24);
    let is_alike = |past: &&Past| {
        let common = past.words.intersection(&last.words).count();
        let together = past.words.union(&last.words).count();
        past.at >= oldest
            && past.outcome == "done"
            && past.playbook.is_none()
            && past.project == last.project
            && past.shape == last.shape
            && common * 100 >= together * ALIKE
    };
    let alike: Vec<_> = all.iter().filter(is_alike).collect();
    // Once is enough: the fourth time does not ask again.
    (alike.len() == min.max(2)).then_some(alike)
}

/// The tools that every task uses. Alone they say nothing.
const COMMON: [&str; 7] = ["Read", "Grep", "Glob", "Edit", "Write", "LS", "TodoWrite"];

/// The longest row of two to five tools that now has come back in enough runs.
pub fn repeated_tools(all: &[Past], min: usize) -> Option<Vec<String>> {
    let last = all.last().filter(|last| last.outcome == "done")?;
    let oldest = last.at - SignedDuration::from_hours(DAYS * 24);
    let recent = |past: &&Past| past.at >= oldest && past.outcome == "done";
    let recent: Vec<_> = all.iter().filter(recent).collect();
    let is_telling = |row: &&[String]| {
        let kinds: BTreeSet<_> = row.iter().collect();
        kinds.len() == row.len() && !row.iter().all(|tool| COMMON.contains(&tool.as_str()))
    };
    let times = |row: &[String]| {
        let has = |past: &&&Past| past.tools.windows(row.len()).any(|one| one == row);
        recent.iter().filter(has).count()
    };
    (2..=5)
        .rev()
        .flat_map(|length| last.tools.windows(length))
        .filter(is_telling)
        .find(|row| times(row) == min.max(2))
        .map(<[String]>::to_vec)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn past(day: i64, request: &str, project: &str) -> Past {
        Past {
            at: Timestamp::UNIX_EPOCH + SignedDuration::from_hours(day * 24),
            run: format!("run-{day}"),
            project: project.into(),
            shape: "ordinary".into(),
            words: keywords(request),
            roles: Vec::new(),
            tools: Vec::new(),
            outcome: "done".into(),
            seconds: 1,
            tokens: 1,
            playbook: None,
        }
    }

    #[test]
    fn the_third_time_is_noticed_once() {
        let report = "Write the weekly progress report for calculus";
        let other = "Write the weekly progress report for physics";
        let all = [
            past(1, report, "uni"),
            past(40, report, "uni"),
            past(41, "Fix the parser crash", "uni"),
            past(42, other, "uni"),
            past(43, report, "work"),
            past(44, report, "uni"),
            past(45, report, "uni"),
        ];
        let noticed: Vec<_> = (1..=all.len())
            .filter(|n| recurring(&all[..*n], 3).is_some())
            .collect();
        assert_eq!(noticed, [6]);
        let dir = tempfile::tempdir().unwrap();
        let habits = Habits::new(dir.path().join("runs.jsonl"));
        for past in &all[..2] {
            habits.record(past).unwrap();
        }
        assert_eq!(habits.all(), all[..2]);
        // Nobody can read the request in the file.
        let text = std::fs::read_to_string(dir.path().join("runs.jsonl")).unwrap();
        assert!(!text.contains("calculus"));
    }

    #[test]
    fn a_row_of_tools_that_comes_back_is_noticed() {
        let with = |day, tools: &[&str]| Past {
            tools: tools.iter().map(ToString::to_string).collect(),
            ..past(day, "anything", "uni")
        };
        let all = [
            with(1, &["Read", "Grep", "Edit", "Bash"]),
            with(2, &["Glob", "Grep", "Edit", "Bash", "Read"]),
            with(3, &["Read", "Grep", "Edit"]),
            with(4, &["Read", "Grep", "Edit", "Bash"]),
        ];
        assert_eq!(repeated_tools(&all[..3], 3), None);
        let row = repeated_tools(&all, 3).unwrap();
        assert_eq!(row, ["Grep", "Edit", "Bash"]);
    }
}
