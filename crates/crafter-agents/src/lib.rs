//! Other companies' agents on this PC (build spec, section 44). Nothing here runs or reads
//! anything until the user has set an agent up. Files are only read, never written.

mod copy;
mod kind;
mod registry;
mod tracker;

pub use copy::{Change, Copy};
pub use kind::{KINDS, Kind, Said, arguments, find, listen};
pub use registry::{Known, Registry};
pub use tracker::{State, Talk, Tracker};
