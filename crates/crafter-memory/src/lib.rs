//! The user's vault: notes, their index, search and what agents remember before they start
//! (build spec, sections 11 to 13). Markdown is the truth; the index can always be rebuilt.

mod index;
mod indexer;
mod lessons;
mod memory;
mod notes;
mod preflight;
mod vault;
mod writer;

pub use index::Changes;
pub use indexer::Indexer;
pub use lessons::{Learned, Lesson};
pub use memory::{Memory, Options};
pub use notes::{Field, Note, slug};
pub use preflight::{Brief, Remembered, Request};
pub use vault::{MARKER, plan};
pub use writer::Saved;

#[cfg(test)]
mod tests;
