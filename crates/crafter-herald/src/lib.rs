//! Herald: the voice in the chat (build spec, section 7). It answers at any time, also
//! while agents work. What it may touch is decided by the gate, as for every agent.

mod commands;
mod conversation;
mod lane;
mod propose;
mod remember;
#[cfg(test)]
mod tests;

pub use commands::{Instant, app_to_open, asked, parse, phrase};
pub use conversation::Exchange;
pub use lane::{Choice, Herald, Host, Options, Start};
pub use propose::{Handoff, Proposal};
pub use remember::{Origin, origin};
