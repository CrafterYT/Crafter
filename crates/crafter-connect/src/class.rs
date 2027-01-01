use serde::{Deserialize, Serialize};

/// What a tool does to the world. The zones of the tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Class {
    Read,
    Draft,
    Outbound,
    Destructive,
    /// Not decided yet, so it does not run.
    Unclassified,
}

impl Class {
    pub const ALL: [Self; 5] = [
        Self::Read,
        Self::Draft,
        Self::Outbound,
        Self::Destructive,
        Self::Unclassified,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Draft => "draft",
            Self::Outbound => "outbound",
            Self::Destructive => "destructive",
            Self::Unclassified => "unclassified",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Read => "Reads",
            Self::Draft => "Drafts",
            Self::Outbound => "Sends",
            Self::Destructive => "Deletes",
            Self::Unclassified => "Not decided",
        }
    }
}

const DESTRUCTIVE: [&str; 9] = [
    "delete", "trash", "remove", "revoke", "purge", "destroy", "erase", "clear", "archive",
];
const OUTBOUND: [&str; 21] = [
    "send", "reply", "forward", "post", "publish", "create", "update", "add", "write", "share",
    "upload", "push", "merge", "submit", "comment", "invite", "respond", "request", "edit", "set",
    "run",
];
const READING: [&str; 8] = [
    "list", "get", "search", "read", "find", "download", "fetch", "view",
];

/// A first guess from the name. The user confirms it before the tool runs.
pub fn seed(tool: &str) -> Class {
    let mut words: Vec<String> = vec![String::new()];
    let mut before = ' ';
    for c in tool.chars() {
        let starts = !c.is_alphanumeric() || c.is_uppercase() && before.is_lowercase();
        if starts {
            words.push(String::new());
        }
        if c.is_alphanumeric()
            && let Some(word) = words.last_mut()
        {
            word.extend(c.to_lowercase());
        }
        before = c;
    }
    let has = |any: &[&str]| words.iter().any(|word| any.contains(&word.as_str()));
    let first = words.iter().find(|word| !word.is_empty());
    let reads = first.is_some_and(|word| READING.contains(&word.as_str()));
    // `get_comments` reads. `get_and_delete` does not.
    if has(&DESTRUCTIVE) {
        Class::Destructive
    } else if reads && !has(&["send", "write", "and"]) {
        Class::Read
    } else if has(&["draft", "drafts"]) && !has(&["send", "submit", "publish"]) {
        Class::Draft
    } else if has(&OUTBOUND) {
        Class::Outbound
    } else if has(&READING) {
        Class::Read
    } else {
        Class::Unclassified
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_give_a_first_guess() {
        for (tool, class) in [
            ("list_issues", Class::Read),
            ("issue_read", Class::Read),
            ("getThread", Class::Read),
            ("get_comments", Class::Read),
            ("get_and_send_report", Class::Outbound),
            ("create_draft", Class::Draft),
            ("send_draft", Class::Outbound),
            ("issue_write", Class::Outbound),
            ("create_event", Class::Outbound),
            ("respond_to_event", Class::Outbound),
            ("trash_message", Class::Destructive),
            ("get_or_delete", Class::Destructive),
            ("suggest_time", Class::Unclassified),
            ("frobnicate", Class::Unclassified),
        ] {
            assert_eq!(seed(tool), class, "{tool}");
        }
    }
}
