//! The window. Shows the state the core reports and passes on what the user asks for.

/// Connects a callback of a window to code that gets the owner, without keeping it alive.
macro_rules! on {
    ($owner:expr, $window:ident.$setter:ident, |$shell:ident $(, $arg:ident)*| $body:expr) => {
        $window.$setter({
            let weak = std::rc::Rc::downgrade($owner);
            move |$($arg),*| {
                if let Some($shell) = weak.upgrade() {
                    $body;
                }
            }
        })
    };
}

mod cards;
mod launch;
mod markdown;
mod orb;
mod sheet;
mod shell;
mod store;
mod terminal;
#[cfg(test)]
mod tests;
mod vault;
mod view;
mod windows;
mod zones;

#[allow(clippy::all, clippy::unwrap_used, clippy::expect_used, clippy::todo)] // Generated code.
mod slint_ui {
    slint::include_modules!();
}

use std::sync::Arc;

use crafter_core::facade::{Command, UiFacade};
use crafter_core::preferences::{OrbTier, UiPreferences};
use crafter_core::{CrafterError, Result};
use slint::ComponentHandle;

use shell::Shell;

pub struct UiOptions {
    pub preferences: UiPreferences,
    /// The finest orb `Auto` may choose on this kind of PC.
    pub orb_ceiling: OrbTier,
    /// How often a second new events may change the window.
    pub batches_per_second: u32,
    pub version: &'static str,
    /// Started only to open the quick bar.
    pub quick_bar_only: bool,
    /// Started with Windows: nothing shows but the tray icon.
    pub in_tray: bool,
}

/// Shows Crafter and returns when the user ends it.
pub fn run(facade: Arc<dyn UiFacade>, options: &UiOptions) -> Result<()> {
    let shell = Shell::new(facade.clone(), options).map_err(failed)?;
    shell
        .window()
        .window()
        .set_maximized(options.preferences.window_maximized);
    if options.quick_bar_only {
        shell.toggle_quick_bar(false);
    }
    if options.in_tray {
        shell.live_in_tray();
    }
    // The window comes first, because the tray icon takes a while.
    if !options.quick_bar_only && !options.in_tray {
        shell.show_window();
    }
    shell.place_tray();
    if options.in_tray && !shell.has_tray() {
        shell.show_window();
    }
    shell.start_looking_around();
    if options.in_tray {
        // Otherwise the main window does this when it shows.
        shell.place_floating();
    }
    slint::run_event_loop_until_quit().map_err(failed)?;

    let (stats, orb) = shell.stats();
    tracing::info!(?stats, ?orb, "window closed");
    let Some(place) = shell.place() else {
        return Ok(());
    };
    match facade.send(Command::SetPreference(place)).blocking_recv() {
        Ok(Err(error)) => tracing::warn!(%error, "window size not saved"),
        Err(_) => tracing::warn!("window size not saved: the core has stopped"),
        Ok(Ok(())) => {}
    }
    Ok(())
}

/// Tells the user why Crafter cannot start. The release build has no console.
pub fn show_start_error(message: &str) -> Result<()> {
    let window = slint_ui::ErrorWindow::new().map_err(failed)?;
    window.set_message(message.into());
    window.run().map_err(failed)
}

fn failed(error: slint::PlatformError) -> CrafterError {
    CrafterError::app("Crafter could not open its window.").with_source(error)
}
