//! `crafter.exe`: starts the core, shows the window, and stops the core when it closes.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::process::ExitCode;

use crafter_app::{App, Handoff, Paths, instance};
use crafter_ui::UiOptions;

fn main() -> ExitCode {
    let Err(error) = run() else {
        return ExitCode::SUCCESS;
    };
    eprintln!("{error}");
    if let Err(error) = crafter_ui::show_start_error(&error.to_string()) {
        eprintln!("{error}");
    }
    ExitCode::FAILURE
}

fn run() -> crafter_app::Result<()> {
    let mut in_tray = false;
    let wanted = match std::env::args_os().nth(1) {
        None => Handoff::Show,
        Some(option) if option == "--quick" => Handoff::Quick,
        Some(option) if option == "--tray" => {
            in_tray = true;
            Handoff::Show
        }
        Some(folder) => Handoff::Open(folder.to_string_lossy().into_owned()),
    };
    let paths = Paths::detect()?;
    let Some(other_starts) = instance::claim(&paths.config)? else {
        // Crafter is open already. It shows what this start asked for.
        return instance::send(&paths.config, &wanted).map(drop);
    };
    let app = App::start(&paths, other_starts)?;
    let options = UiOptions {
        preferences: app.settings.ui.clone(),
        orb_ceiling: app.settings.limits().orb_tier,
        batches_per_second: app.settings.limits().ui_event_hz,
        version: env!("CARGO_PKG_VERSION"),
        quick_bar_only: wanted == Handoff::Quick,
        in_tray,
    };
    if let Handoff::Open(_) = wanted {
        app.hand_off(wanted);
    }
    let shown = crafter_ui::run(app.facade(), &options);
    app.shutdown();
    shown
}
