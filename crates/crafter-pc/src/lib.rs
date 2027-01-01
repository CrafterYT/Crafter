//! What the Hand can do with this PC (build spec, section 21.1): apps, windows and the
//! controls inside them. What it may do is decided in `rules`, by whoever calls.

mod apps;
mod assistants;
mod controls;
mod input;
pub mod rules;
mod state;
mod windows_list;

pub use apps::{App, apps, find, open};
pub use assistants::{Assistant, assistant};
pub use controls::{Control, click, controls, type_text};
pub use input::{keys, lock, power};
pub use state::{Now, UserInput, battery, now};
pub use windows_list::{Window, close, focus, windows};

use crafter_core::CrafterError;

pub(crate) fn failed(what: &'static str) -> impl Fn(windows::core::Error) -> CrafterError {
    move |error| CrafterError::app(what).with_source(error)
}
