//! Which app was in front, and when (build spec, section 19). Never a title, a key, a picture
//! or an address.

mod names;
mod spans;
mod system;

pub use names::app_name;
pub use spans::{Journal, Span, by_app, length};
pub use system::{Seen, look};
