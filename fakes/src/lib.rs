//! Stand-ins used by tests, so the suite never needs a Claude subscription.
//!
//! The fake `claude` program, MCP server and PC arrive with the phases that use them.

mod clock;
mod hive;
mod runtime;
mod terminal;
mod vault;

pub use clock::FakeClock;
pub use hive::FakeHive;
pub use runtime::{FakeRuntime, Script, Step};
