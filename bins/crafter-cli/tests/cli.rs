#![allow(clippy::unwrap_used)] // A failure here should fail the test.

use std::process::{Command, Output};

use crafter_bridge::instance::{self, Handoff};
use crafter_config::Paths;

fn crafter(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_crafter-cli"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn version_and_help_print_normally() {
    for flag in ["--version", "-V"] {
        let output = crafter(&[flag]);
        assert!(output.status.success());
        let expected = format!("crafter {}", env!("CARGO_PKG_VERSION"));
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim_end(), expected);
    }
    assert!(String::from_utf8_lossy(&crafter(&["--help"]).stdout).contains("Usage: crafter"));
}

#[test]
fn mistakes_are_explained() {
    for (args, code, message) in [
        (
            vec!["no-such-folder"],
            1,
            "There is no folder no-such-folder.",
        ),
        (vec!["--open"], 2, "Unknown option --open."),
        (vec!["My", "folder"], 2, "A path with spaces needs quotes."),
    ] {
        let output = crafter(&args);
        assert_eq!(output.status.code(), Some(code));
        let said = String::from_utf8_lossy(&output.stderr);
        assert!(said.contains(message), "{said}");
    }
}

/// The test plays the running Crafter, so no window opens.
#[test]
fn a_folder_reaches_the_running_crafter() {
    let data = tempfile::tempdir().unwrap();
    let folder = data.path().join("100% C++ & more");
    std::fs::create_dir(&folder).unwrap();
    // The program finds the pipe through the app's files, so the app must seem to be there.
    let command = data.path().join("crafter-cli.exe");
    std::fs::copy(env!("CARGO_BIN_EXE_crafter-cli"), &command).unwrap();
    std::fs::write(data.path().join("crafter.exe"), "").unwrap();
    std::fs::write(data.path().join("portable.flag"), "").unwrap();
    let paths = Paths::under(&data.path().join("data"));
    let running = instance::claim(&paths.config).unwrap().unwrap();
    let (sender, receiver) = std::sync::mpsc::channel();
    running.listen(move |m| sender.send(m).unwrap()).unwrap();

    let full = folder.to_str().unwrap().to_owned();
    for (args, wanted) in [
        (vec!["."], Handoff::Open(full.clone())),
        (
            vec![r"..\100% C++ & more\"],
            Handoff::Open(format!("{full}\\")),
        ),
        (vec![], Handoff::Show),
        (vec!["--quick"], Handoff::Quick),
    ] {
        let status = Command::new(&command)
            .args(&args)
            .current_dir(&folder)
            .env_remove("CRAFTER_DATA_DIR")
            .status()
            .unwrap();
        assert!(status.success(), "{args:?}");
        let got = receiver.recv_timeout(std::time::Duration::from_secs(5));
        assert_eq!(got.unwrap(), wanted);
    }
}
