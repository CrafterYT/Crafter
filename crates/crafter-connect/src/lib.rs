//! Connections: MCP servers that some agents get, and what each of their tools may do
//! (build spec, section 20). Crafter never sees a password; a key that a server needs lies
//! in the Windows Credential Manager.

mod browser;
mod class;
mod registry;
pub mod secrets;

pub use browser::Visits;
pub use class::{Class, seed};
pub use registry::{Connection, Connections, tool_name};

/// What happens to one call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Judged {
    Run,
    /// The user sees exactly this and decides.
    Hold(Held),
    Refuse(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub class: Class,
    /// What the agent wants, after "wants to".
    pub detail: String,
    /// All that would be sent, as it is.
    pub preview: String,
}
