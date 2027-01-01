//! Runs the real program from a folder with `portable.flag`.

#![allow(clippy::unwrap_used)] // A failure here should fail the test.

use std::fs;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::Duration;

/// Starts the program and closes its window as soon as there is one.
fn run_portable(folder: &Path) -> Output {
    let exe = folder.join("crafter.exe");
    fs::copy(env!("CARGO_BIN_EXE_crafter"), &exe).unwrap();
    fs::write(folder.join("portable.flag"), "").unwrap();
    let mut program = Command::new(exe)
        .env_remove("CRAFTER_DATA_DIR")
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let pid = program.id().to_string();
    for _ in 0..100 {
        if program.try_wait().unwrap().is_some() {
            return program.wait_with_output().unwrap();
        }
        // Closes the real window only, like its close button. `taskkill` also closes a hidden
        // helper window, and without that one the program cannot end.
        let close = format!(
            "$p = Get-Process -Id {pid}; if ($p.MainWindowTitle -eq 'Crafter') {{ $p.CloseMainWindow() }}"
        );
        Command::new("powershell")
            .args(["-NoProfile", "-Command", &close])
            .output()
            .unwrap();
        thread::sleep(Duration::from_millis(200));
    }
    program.kill().unwrap();
    panic!("the window did not open and close");
}

#[test]
fn starts_stops_and_writes_only_below_its_own_folder() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join(r"data\config");
    fs::create_dir_all(&config).unwrap();
    // Otherwise closing the window leaves it in the tray.
    fs::write(config.join("settings.toml"), "[ui]\nkeep_running = false\n").unwrap();
    let output = run_portable(dir.path());
    assert!(output.status.success(), "{output:?}");

    let logs: Vec<_> = fs::read_dir(dir.path().join(r"data\state\logs"))
        .unwrap()
        .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect();
    assert_eq!(logs.len(), 1);
    assert!(logs[0].contains("core started") && logs[0].contains("core stopping"));
    assert!(logs[0].contains(r#""portable":true"#));
    let settings = fs::read_to_string(dir.path().join(r"data\config\settings.toml")).unwrap();
    assert!(settings.contains("window_width = "), "{settings}");
}

#[test]
fn invalid_settings_stop_the_start_with_a_plain_message() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join(r"data\config");
    fs::create_dir_all(&config).unwrap();
    fs::write(
        config.join("settings.toml"),
        "[profile]\nactive = \"turbo\"",
    )
    .unwrap();
    let output = run_portable(dir.path());
    assert!(!output.status.success());
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(message.contains("settings.toml is not valid"), "{message}");
}
