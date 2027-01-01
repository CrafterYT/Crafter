//! The user's own things: Launch items, shortcuts, recent folders and the project folder
//! (build spec, sections 43 and 45). Only the user changes them.

mod desktop;
mod folders;
pub mod integration;
mod keybinds;
mod launchpad;
mod table;

pub use desktop::{Desktop, WindowsDesktop, split_words};
pub use launchpad::{Launchpad, Outcome, Work};
