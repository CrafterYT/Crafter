//! Starts programs so that they, and everything they start, can be stopped (build spec,
//! section 24).

mod job;
mod memory;
mod process;

pub use job::{Job, Limits, Usage};
pub use memory::free_memory;
pub use process::{Launch, Process, Stopped, minimal_env};

#[cfg(test)]
mod tests;
