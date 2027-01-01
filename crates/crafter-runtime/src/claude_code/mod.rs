//! Claude Code as a runtime (build spec, section 9). Everything that knows its flags, files
//! and output is in this module. `docs/interfaces.md` says what was checked, and how.

mod adapter;
mod files;
mod probe;
mod rehearsal;
mod stream;

pub use adapter::{ClaudeCode, Options, Route, Timeouts};
pub use files::settings;
pub use probe::{Found, find, look, run};
pub use rehearsal::{Call, Rehearsal};
