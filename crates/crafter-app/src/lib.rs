//! Puts the parts together: start-up, the command loop, logging and shutdown.

mod agent_tools;
mod backup;
mod blueprint;
mod claude;
mod comforts;
mod core_loop;
mod daily;
#[cfg(test)]
mod daily_tests;
mod extensions;
mod hand;
mod hotkeys;
mod lanes;
mod lifecycle;
mod logging;
mod office;
mod output;
mod outside;
mod sessions;
mod sheet;
#[cfg(test)]
mod stage;
mod terminals;
mod vault;
mod voice;
mod wires;
mod zones;

pub use crafter_bridge::instance::{self, Handoff};
pub use crafter_config::Paths;
pub use crafter_core::Result;
pub use lifecycle::App;
