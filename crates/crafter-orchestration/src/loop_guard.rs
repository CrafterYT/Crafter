//! Notices an agent that goes in circles (build spec, section 25.2).

use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash, Hasher};

use serde_json::Value;

#[derive(Debug, Clone, Copy)]
pub struct LoopLimits {
    pub max_identical: usize,
    pub window: usize,
    pub poll_budget: usize,
    pub max_calls_without_checkpoint: usize,
}

/// The calls of one session.
pub(crate) struct Guard {
    limits: LoopLimits,
    /// The last ones, the newest at the end.
    calls: VecDeque<u64>,
    /// Reads since the last write.
    reads: Vec<u64>,
    since_checkpoint: usize,
    pub trips: usize,
}

impl Guard {
    pub fn new(limits: LoopLimits) -> Self {
        Self {
            limits,
            calls: VecDeque::new(),
            reads: Vec::new(),
            since_checkpoint: 0,
            trips: 0,
        }
    }

    pub fn checkpoint(&mut self) {
        self.since_checkpoint = 0;
    }

    /// Takes the next call. Tells what is wrong if it goes in circles.
    pub fn see(&mut self, tool: &str, input: &Value) -> Option<String> {
        let mut hasher = DefaultHasher::new();
        (tool, input.to_string()).hash(&mut hasher);
        let call = hasher.finish();
        self.calls.push_back(call);
        let kept = self.limits.window.max(self.limits.max_identical);
        if self.calls.len() > kept {
            self.calls.pop_front();
        }
        self.since_checkpoint += 1;
        if matches!(tool, "Read" | "Glob" | "Grep") {
            self.reads.push(call);
        } else {
            self.reads.clear();
        }

        let trouble = self.circle(call)?;
        // The next trip needs new evidence.
        self.calls.clear();
        self.reads.clear();
        self.since_checkpoint = 0;
        self.trips += 1;
        Some(format!(
            "{trouble} Change your approach, or hand in what you have as a partial result."
        ))
    }

    fn circle(&self, call: u64) -> Option<String> {
        let limits = &self.limits;
        let same = self.calls.iter().rev().take_while(|c| **c == call).count();
        if same >= limits.max_identical {
            return Some(format!("You have repeated this call {same} times."));
        }
        let window = limits.window.max(4);
        let last: Vec<_> = self.calls.iter().rev().take(window).collect();
        let swings = last.iter().zip(last.iter().skip(2)).all(|(a, b)| a == b);
        if last.len() == window && last[0] != last[1] && swings {
            return Some("You keep going back and forth between two calls.".into());
        }
        if self.reads.iter().filter(|c| **c == call).count() > limits.poll_budget {
            return Some("You keep reading the same thing, and nothing has changed.".into());
        }
        if self.since_checkpoint >= limits.max_calls_without_checkpoint {
            return Some("You have worked for long without a checkpoint.".into());
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn trips(calls: &[(&str, &str)]) -> Vec<usize> {
        let mut guard = Guard::new(LoopLimits {
            max_identical: 3,
            window: 6,
            poll_budget: 5,
            max_calls_without_checkpoint: 20,
        });
        let calls = calls.iter().enumerate();
        let is_circle = |(n, (tool, what)): (usize, &(&str, &str))| {
            guard.see(tool, &json!({"x": what})).map(|_| n + 1)
        };
        calls.filter_map(is_circle).collect()
    }

    #[test]
    fn circles_are_noticed_and_ordinary_work_is_not() {
        assert_eq!(trips(&[("Bash", "a"); 6]), [3, 6]);
        assert_eq!(trips(&[("Read", "a"), ("Read", "b")].repeat(3)), [6]);
        let polling = [("Read", "a"), ("Read", "b"), ("Read", "c")].repeat(6);
        assert_eq!(trips(&polling), [16]);
        // A change in between makes reading again sensible.
        let edits = ["1", "2", "3", "4", "5", "6"];
        let work = edits
            .iter()
            .flat_map(|n| [("Read", "a"), ("Edit", *n), ("Bash", "test")]);
        assert_eq!(trips(&work.collect::<Vec<_>>()), Vec::<usize>::new());
        let names: Vec<_> = (0..25).map(|n| n.to_string()).collect();
        let endless: Vec<_> = names.iter().map(|n| ("Edit", n.as_str())).collect();
        assert_eq!(trips(&endless), [20]);
    }
}
