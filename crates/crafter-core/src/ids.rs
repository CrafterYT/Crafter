//! Typed identifiers, so a task id cannot be passed where a run id is expected.

use serde::{Deserialize, Serialize};

macro_rules! ids {
    ($($(#[$doc:meta])* $name:ident),+ $(,)?) => {$(
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub String);

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_owned())
            }
        }
    )+};
}

ids! {
    /// `run-0142`
    RunId,
    /// `T-0142.03`
    TaskId,
    /// `builder-1`
    AgentId,
    /// One Claude Code session.
    SessionId,
    /// One chat message or card.
    MessageId,
}

impl SessionId {
    pub fn generate() -> Self {
        Self(ulid::Ulid::generate().to_string())
    }
}

impl MessageId {
    pub fn generate() -> Self {
        Self(ulid::Ulid::generate().to_string())
    }
}
