//! What Crafter knows about the user and how they work (build spec, section 16). Only the
//! user puts something in: by saying it, or by accepting a proposal.

mod facts;
mod habits;
mod inbox;

pub use facts::{Fact, SECTIONS, Source, add, facts, forget, persona, rules};
pub use habits::{Habits, Past, keywords, recurring, repeated_tools};
pub use inbox::{
    Capture, Item, captures, decide, items, notes, notes_below, propose_fact, settle_capture,
};
