//! What the window can ask about other companies' agents.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OthersCommand {
    SetUp {
        id: String,
        /// King may give it work. Otherwise Crafter only shows its sessions.
        control: bool,
        /// Only for the user's own agent.
        command: String,
    },
    TurnOff(String),
    /// Starts it once, only to ask for its version.
    Test(String),
    /// Gives a session that has ended a new task.
    GoOn {
        agent: String,
        session: String,
        text: String,
    },
}
