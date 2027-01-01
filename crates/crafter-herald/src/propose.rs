//! What Herald may suggest. Nothing of it happens without the user (build spec, section 7.4).

use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handoff {
    pub title: String,
    pub goal: String,
    pub why: String,
    pub playbook: Option<String>,
    /// For the Hand, which uses apps and sends things, not for King.
    pub hand: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Proposal {
    Handoff(Handoff),
    Playbook(String),
    Remind {
        when: String,
        text: String,
    },
    Note(String),
    /// Takes back what was just saved about the user.
    Forget {
        section: String,
        text: String,
    },
}

impl Proposal {
    /// From a call of `crafter_propose`. An error goes back to the model.
    pub fn read(kind: &str, given: &Value) -> Result<Self, String> {
        let field = |name: &str| given[name].as_str().unwrap_or_default().trim().to_owned();
        let needed = |name: &str| match field(name) {
            text if text.is_empty() => Err(format!("A {kind} needs \"{name}\".")),
            text => Ok(text),
        };
        Ok(match kind {
            "handoff" => Self::Handoff(Handoff {
                title: needed("title")?,
                goal: needed("goal")?,
                why: field("why"),
                playbook: Some(field("playbook")).filter(|name| !name.is_empty()),
                hand: field("to") == "hand",
            }),
            "playbook" => Self::Playbook(needed("name")?),
            "reminder" => Self::Remind {
                when: needed("when")?,
                text: needed("text")?,
            },
            "note" => Self::Note(needed("path")?),
            _ => return Err("Kinds: handoff, playbook, reminder, note.".into()),
        })
    }

    pub(crate) fn label(&self) -> String {
        match self {
            Self::Handoff(handoff) => {
                let to = if handoff.hand { "the Hand" } else { "King" };
                format!("Send \"{}\" to {to}", handoff.title)
            }
            Self::Playbook(name) => format!("Start '{name}'"),
            Self::Remind { when, text } => format!("Remind me {when}: {text}"),
            Self::Note(path) => {
                let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
                format!("Open {name}")
            }
            Self::Forget { text, .. } => format!("Saved to your profile: {text}. Undo"),
        }
    }

    pub(crate) fn icon(&self) -> &'static str {
        match self {
            Self::Handoff(_) => "right",
            Self::Playbook(_) => "book",
            Self::Remind { .. } => "clock",
            Self::Note(_) => "file",
            Self::Forget { .. } => "you",
        }
    }
}

/// Whether the user's own words ask for work. The model does not decide this: its input may
/// come from a file or a web page. `name` is what the user calls the assistant.
pub(crate) fn asks_for_work(text: &str, name: &str) -> bool {
    const WORK: [&str; 32] = [
        "add",
        "build",
        "change",
        "clean",
        "convert",
        "create",
        "delete",
        "do",
        "draft",
        "edit",
        "finish",
        "fix",
        "generate",
        "get",
        "implement",
        "install",
        "let",
        "make",
        "merge",
        "move",
        "organise",
        "organize",
        "refactor",
        "remove",
        "rename",
        "replace",
        "rewrite",
        "run",
        "set",
        "test",
        "update",
        "write",
    ];
    let (text, name) = (text.to_lowercase(), name.to_lowercase());
    let words = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty());
    // "Please", "can you" and the like say nothing about the wish itself.
    let polite = [
        "please", "can", "could", "would", "will", "you", "hey", "ok", "now", "and", "then",
        "just", "go", "ahead",
    ];
    let mut words = words.skip_while(|word| {
        polite.contains(word)
            || name
                .split(|c: char| !c.is_alphanumeric())
                .any(|part| part == *word)
    });
    words.next().is_some_and(|first| WORK.contains(&first))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_the_users_own_words_start_work() {
        for yes in [
            "Fix the test",
            "can you please add a search?",
            "Hey Iron Man, write the outline",
        ] {
            assert!(asks_for_work(yes, "Iron Man"), "{yes}");
        }
        for no in [
            "How do I fix the test?",
            "What is running?",
            "the build is slow",
            "",
        ] {
            assert!(!asks_for_work(no, "Iron Man"), "{no}");
        }
    }

    #[test]
    fn a_proposal_needs_its_parts() {
        let read = |kind, given| Proposal::read(kind, &given);
        assert!(
            read("handoff", json!({"title": "A"}))
                .unwrap_err()
                .contains("goal")
        );
        assert!(read("approve", json!({})).is_err());
        let note = read("note", json!({"path": "Hive/a/b.md"})).unwrap();
        assert_eq!(note.label(), "Open b.md");
    }
}
