//! What the window can ask about connections (build spec, section 20).

/// Never shown, not even in a log.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(..)")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectCommand {
    /// One that Crafter knows: `github` or `browser`.
    AddKnown(String),
    Add {
        name: String,
        /// An address that starts with https://, or a command.
        target: String,
        /// The name of the key it needs, or nothing.
        key: String,
    },
    Remove(String),
    Switch {
        id: String,
        on: bool,
    },
    /// Starts it once to see which tools it has.
    Look(String),
    Classify {
        id: String,
        tool: String,
        class: String,
    },
    AllowRole {
        id: String,
        role: String,
        on: bool,
    },
    SaveKey {
        id: String,
        name: String,
        key: Secret,
    },
}
