//! King: takes a request, makes a plan, hands out the tasks, checks what comes back and
//! writes it all down (build spec, sections 6, 8 and 14).

mod king;
mod loop_guard;
mod plan;
mod playbook;
mod records;
mod result;
mod review;
mod roles;
mod saved;
#[cfg(test)]
mod tests;

pub use king::{Choice, Duty, Found, King, Limits, Office, Outcome, Project};
pub use loop_guard::LoopLimits;
pub use plan::{Plan, Shape, Step, classify};
pub use playbook::{Play, Playbook, playbook_note};
pub use result::{AgentResult, Verdict};
pub use roles::{Role, load_roles};
