//! Where Crafter keeps its files, and how its settings are read and changed.

mod loader;
mod models;
mod paths;
mod settings;

pub use loader::{current_setting, load_settings, read_document, set_setting, write_document};
pub use models::{Model, Speed, load_models};
pub use paths::{Paths, documents};
pub use settings::*;
