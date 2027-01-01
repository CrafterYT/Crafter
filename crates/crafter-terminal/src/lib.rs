//! Real shells for the terminal view (build spec, section 42.3).
//!
//! They belong to the user: zones do not apply to them, and nothing here can be reached by an
//! agent.

mod colours;
mod keys;
mod shells;
mod tab;

pub use shells::{Program, find};
pub use tab::Tab;

#[cfg(test)]
mod tests;
