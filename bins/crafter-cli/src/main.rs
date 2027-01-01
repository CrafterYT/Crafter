//! The `crafter` command. Packaging installs it as `bin\crafter.exe`; it is built as
//! `crafter-cli.exe` because `crafter.exe` is the app itself.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::{Command, ExitCode};

use crafter_bridge::instance::{self, Handoff};
use crafter_config::Paths;
use crafter_core::{CrafterError, Result};
use crafter_launch::integration::{Entry, Integration};

const HELP: &str = "Crafter

Usage: crafter [FOLDER] [OPTIONS]

  crafter             Show Crafter
  crafter .           Open this folder as the project folder
  crafter <FOLDER>    Open another folder

Options:
      --quick    Open the quick bar
      --entries <LIST>  Set the entries in Windows: menu, path, start-menu, desktop,
                        autostart, with commas between them, or none
  -h, --help     Show this help
  -V, --version  Show the version";

fn main() -> ExitCode {
    let arguments: Vec<OsString> = std::env::args_os().skip(1).collect();
    let texts: Vec<_> = arguments.iter().map(|a| a.to_string_lossy()).collect();
    let texts: Vec<_> = texts.iter().map(AsRef::as_ref).collect();
    let wanted = match texts[..] {
        ["-V" | "--version"] => {
            println!("crafter {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        ["-h" | "--help"] => {
            println!("{HELP}");
            return ExitCode::SUCCESS;
        }
        // For the installer. Everything that is not named is taken away.
        ["--entries", wanted] => {
            return match set_entries(wanted) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::FAILURE
                }
            };
        }
        [] => Handoff::Show,
        ["--quick"] => Handoff::Quick,
        [folder] if !folder.starts_with('-') => match full_path(folder) {
            Ok(path) => Handoff::Open(path),
            Err(error) => {
                eprintln!("{error}");
                return ExitCode::FAILURE;
            }
        },
        [option] => {
            eprintln!("Unknown option {option}. Try: crafter --help");
            return ExitCode::from(2);
        }
        _ => {
            eprintln!("Give one folder. A path with spaces needs quotes.");
            return ExitCode::from(2);
        }
    };
    match show(&wanted) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// Only the terminal knows where `.` is, so the path is completed here. Crafter decides
/// whether it may be opened.
fn full_path(folder: &str) -> Result<String> {
    // `crafter "D:\My folder\"` arrives with a quote at its end.
    let path = std::path::absolute(folder.trim_end_matches('"'));
    let path = path
        .ok()
        .filter(|path| path.is_dir())
        .ok_or_else(|| CrafterError::app(format!("There is no folder {folder}.")))?;
    Ok(path.to_string_lossy().into_owned())
}

/// Such as `menu,path`, or `none`.
fn set_entries(wanted: &str) -> Result<()> {
    let windows = Integration::new(app()?);
    let wanted: Vec<_> = wanted.split(',').collect();
    for entry in Entry::ALL {
        windows.set(entry, wanted.contains(&entry.id()))?;
    }
    Ok(())
}

/// Tells the running Crafter, or starts it.
fn show(wanted: &Handoff) -> Result<()> {
    let app = app()?;
    if instance::send(&Paths::of(&app)?.config, wanted)? {
        return Ok(());
    }
    let mut start = Command::new(&app);
    match wanted {
        Handoff::Show => {}
        Handoff::Quick => drop(start.arg("--quick")),
        Handoff::Open(path) => drop(start.arg(path)),
    }
    start.spawn().map(drop).map_err(|e| {
        CrafterError::app(format!("Could not start {}.", app.display())).with_source(e)
    })
}

/// `crafter.exe` is one folder up from `bin\`, or beside `crafter-cli.exe` in a build folder.
fn app() -> Result<PathBuf> {
    let own = std::env::current_exe()
        .map_err(|e| CrafterError::app("Crafter could not find its own folder.").with_source(e))?;
    let folder = own.parent();
    let folder = match own.file_stem() {
        Some(name) if name.eq_ignore_ascii_case("crafter") => folder.and_then(|f| f.parent()),
        _ => folder,
    };
    folder
        .map(|folder| folder.join("crafter.exe"))
        .filter(|app| app.is_file())
        .ok_or_else(|| CrafterError::app("crafter.exe is missing. Install Crafter again."))
}
