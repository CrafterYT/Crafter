//! The permission gate with the places of this PC, and what else follows a changed rule.

use std::path::PathBuf;
use std::sync::Arc;

use crafter_config::Paths;
use crafter_core::board::Board;
use crafter_core::clock::SystemClock;
use crafter_core::event::Event;
use crafter_core::zones::Zones;
use crafter_memory::Note;
use crafter_permissions::Gate;

pub(crate) fn open(paths: &Paths, board: Arc<Board>) -> Gate {
    Gate::open(
        paths.permissions(),
        paths.grants(),
        &always_locked(paths),
        Arc::new(SystemClock),
        board,
    )
}

/// Crafter's own files, and where Windows and browsers keep keys and passwords. Folders
/// named `.ssh`, `.claude` and the like are locked wherever they are.
fn always_locked(paths: &Paths) -> Vec<PathBuf> {
    let mut locked = vec![paths.config.clone(), paths.state.clone()];
    // Whoever changes the programs could switch the lock off.
    if let Ok(program) = std::env::current_exe() {
        locked.push(program.with_file_name("crafter.exe"));
        locked.push(program.with_file_name("crafter-hook.exe"));
        locked.push(program.with_file_name("crafter-mcp.exe"));
        locked.push(program);
    }
    let inside = |variable: &str, folders: &[&str]| {
        let base = std::env::var_os(variable).map(PathBuf::from);
        let folders = folders.iter().filter_map(|f| Some(base.as_ref()?.join(f)));
        folders.collect::<Vec<_>>()
    };
    locked.extend(inside(
        "LOCALAPPDATA",
        &[
            r"Google\Chrome\User Data",
            r"Microsoft\Edge\User Data",
            r"BraveSoftware\Brave-Browser\User Data",
            r"Chromium\User Data",
            r"Vivaldi\User Data",
            r"Mozilla\Firefox",
            r"Microsoft\Credentials",
            r"Microsoft\Vault",
            r"Microsoft\Protect",
        ],
    ));
    locked.extend(inside(
        "APPDATA",
        &[
            r"Mozilla\Firefox",
            r"Opera Software",
            r"Claude",
            r"Microsoft\Credentials",
            r"Microsoft\Vault",
            r"Microsoft\Protect",
            r"gnupg",
            r"GitHub CLI",
        ],
    ));
    locked.extend(inside("SystemRoot", &[r"System32\config"]));
    locked
}

/// Tells the window which zone a folder has that was just opened.
pub(crate) fn add_zone(gate: &Gate, event: &mut Event) {
    let Event::ProjectChanged(project) = event else {
        return;
    };
    let path = project.get("path").and_then(|path| path.as_str());
    let place = path.and_then(|path| gate.look_at(path).ok());
    if let Some(place) = place {
        let zone = serde_json::to_value(place.zone).unwrap_or_default();
        project.insert("zone".into(), zone);
        let listed = place.always || place.rule.is_some();
        project.insert("listed".into(), listed.into());
    }
}

/// Takes the next grant off the list when its time is over.
pub(crate) fn end_grants_in_time(gate: &Arc<Gate>) {
    let Some(end) = gate.next_end() else { return };
    let gate = gate.clone();
    tokio::spawn(async move {
        let left = end.duration_since(jiff::Timestamp::now());
        tokio::time::sleep(left.try_into().unwrap_or_default()).await;
        gate.sweep();
        end_grants_in_time(&gate);
    });
}

/// The rules as notes, for reading only.
pub(crate) fn notes(zones: &Zones) -> [(&'static str, Note); 2] {
    let cell = |text: &str| text.replace('|', r"\|");
    let rules: String = zones
        .rules
        .iter()
        .map(|rule| {
            let zone = serde_json::to_value(rule.zone).unwrap_or_default();
            let zone = zone.as_str().unwrap_or("red").to_owned();
            format!("| `{}` | {zone} |\n", cell(&rule.path))
        })
        .collect();
    let known: String = zones
        .remembered
        .iter()
        .map(|known| {
            format!(
                "| {} | {} | `{}` |\n",
                known.role,
                known.op.id(),
                cell(&known.path)
            )
        })
        .collect();
    let hint = "Crafter writes this note. Changes here have no effect; use the Zones page.";
    [
        (
            "00-System/Zones/current-zones.md",
            Note::new("system", "Current zones", "Where agents can go right now.").with_body(
                format!("# Current zones\n\n{hint} Everything not listed is locked.\n\n| Folder | Zone |\n|---|---|\n{rules}"),
            ),
        ),
        (
            "00-System/Zones/remembered-decisions.md",
            Note::new("system", "Remembered decisions", "What you always allow in yellow zones.")
                .with_body(format!("# Remembered decisions\n\n{hint}\n\n| Role | May | Where |\n|---|---|---|\n{known}")),
        ),
    ]
}
