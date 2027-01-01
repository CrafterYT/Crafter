//! Who may do what where (build spec, section 23). Everything that is not allowed is
//! locked, and anything that cannot be understood is refused.

mod engine;
pub mod fsops;
mod gate;
mod places;
mod rules;
mod shell;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tool_tests;
mod tools;

pub use engine::{Request, decide};
pub use gate::{Ask, Asker, Gate, Verdict};
pub use places::{Place, expand, holds_secrets, is_secret, is_sensitive};
pub use rules::looser;
pub use shell::ShellPolicy;
pub use tools::{Session, deny_rules};
