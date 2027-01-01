//! What Crafter itself saw an agent do, and whether its result agrees (build spec,
//! section 8.6).

use std::collections::BTreeSet;
use std::fmt::Write;

use serde_json::Value;

use crate::result::{AgentResult, Status};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Change {
    pub path: String,
    pub before: String,
    pub after: String,
}

/// The tools that ended well, from the stream of the session and not from the agent.
#[derive(Debug, Clone, Default)]
pub(crate) struct Seen {
    pub changes: Vec<Change>,
    /// Commands, and whether they went well.
    pub commands: Vec<(String, bool)>,
}

impl Seen {
    pub fn note(&mut self, tool: &str, input: &Value, ok: bool) {
        let text = |name: &str| input[name].as_str().unwrap_or_default().to_owned();
        match tool {
            "Bash" | "PowerShell" => self.commands.push((text("command"), ok)),
            "Write" if ok => self.changes.push(Change {
                path: text("file_path"),
                before: String::new(),
                after: text("content"),
            }),
            "Edit" if ok => self.changes.push(Change {
                path: text("file_path"),
                before: text("old_string"),
                after: text("new_string"),
            }),
            _ => {}
        }
    }

    pub fn files(&self) -> BTreeSet<&str> {
        self.changes
            .iter()
            .map(|change| change.path.as_str())
            .collect()
    }

    pub fn lines(&self) -> usize {
        let size = |change: &Change| {
            change
                .before
                .lines()
                .count()
                .max(change.after.lines().count())
        };
        self.changes.iter().map(size).sum()
    }

    /// The changes one after the other, for a Reviewer.
    pub fn diff(&self, longest: usize) -> String {
        let mut diff = String::new();
        for change in &self.changes {
            let _ = writeln!(diff, "=== {}", change.path);
            for (mark, text) in [('-', &change.before), ('+', &change.after)] {
                for line in text.lines() {
                    let _ = writeln!(diff, "{mark}{line}");
                }
            }
        }
        if diff.len() > longest {
            diff.truncate(diff.floor_char_boundary(longest));
            diff.push_str("\n… (cut; read the files)");
        }
        diff
    }
}

/// Why a result cannot be accepted as it is.
pub(crate) fn doubts(result: &AgentResult, seen: &Seen, writes: bool) -> Vec<String> {
    let mut doubts = Vec::new();
    if result.status != Status::Completed {
        doubts.push(format!("It is not completed: {}", result.summary));
        doubts.extend(result.open_items.iter().cloned());
        return doubts;
    }
    if result.summary.trim().is_empty() {
        doubts.push("The summary is empty.".into());
    }
    for check in &result.checks {
        if !check.passed {
            doubts.push(format!("The check \"{}\" failed.", check.name));
            continue;
        }
        // The last time counts: a test may fail before it is made to pass.
        let mut runs = seen.commands.iter().rev();
        let run = runs.find(|(command, _)| command.contains(check.name.trim()));
        match run {
            Some((_, true)) => {}
            Some((_, false)) => doubts.push(format!("\"{}\" did not end well.", check.name)),
            None if writes => doubts.push(format!(
                "The check \"{}\" was not run. The name of a check is the command.",
                check.name
            )),
            None => {}
        }
    }
    doubts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::result::read;
    use serde_json::json;

    #[test]
    fn a_result_is_compared_with_what_was_seen() {
        let given = json!({"status": "completed", "summary": "Done.",
            "checks": [{"name": "cargo test", "passed": true}]});
        let result: AgentResult = read(&given).unwrap();
        let mut seen = Seen::default();
        assert!(doubts(&result, &seen, true)[0].contains("not run"));
        seen.note("Bash", &json!({"command": "cargo test -q"}), false);
        assert!(doubts(&result, &seen, true)[0].contains("did not end well"));
        seen.note("Bash", &json!({"command": "cargo test -q"}), true);
        assert_eq!(doubts(&result, &seen, true), Vec::<String>::new());
        let partial = json!({"status": "partial", "summary": "Half.", "open_items": ["b"]});
        assert_eq!(doubts(&read(&partial).unwrap(), &seen, true).len(), 2);
        assert!(read::<AgentResult>(&json!({"status": "great"})).is_err());
    }

    #[test]
    fn only_changes_that_worked_are_kept() {
        let mut seen = Seen::default();
        seen.note(
            "Write",
            &json!({"file_path": "a", "content": "1\n2\n3"}),
            true,
        );
        seen.note("Write", &json!({"file_path": "b", "content": "1"}), false);
        let edit = json!({"file_path": "a", "old_string": "1", "new_string": "x\ny"});
        seen.note("Edit", &edit, true);
        assert_eq!((seen.files().len(), seen.lines()), (1, 5));
        assert!(seen.diff(1000).ends_with("=== a\n-1\n+x\n+y\n"));
        assert!(seen.diff(10).contains("(cut"));
    }
}
