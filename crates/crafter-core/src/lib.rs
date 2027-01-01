//! Types shared by every Crafter crate: events, commands, errors, ids and the clock.

pub mod board;
pub mod bus;
pub mod clock;
pub mod connect;
pub mod error;
pub mod event;
pub mod facade;
pub mod ids;
pub mod injection;
pub mod launch;
pub mod model;
pub mod money;
pub mod others;
pub mod preferences;
pub mod redact;
pub mod states;

pub use error::{CrafterError, ErrorClass, Result};
pub mod terminal;
pub mod vault;
pub mod zones;
