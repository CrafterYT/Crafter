//! The rows of "Folders and Windows": Crafter's entries in Windows, backup and restore.

use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crafter_config::Paths;
use crafter_core::{CrafterError, Result};
use crafter_launch::integration::{Entry, Integration};
use crafter_memory::Memory;
use serde_json::Value;

use crate::backup::{self, Plan};

const ENTRIES: [(Entry, &str, &str); 5] = [
    (
        Entry::Menu,
        "Open with Crafter",
        "In the right-click menu of folders. On Windows 11 it is under Show more options.",
    ),
    (
        Entry::Path,
        "crafter command",
        "Type crafter . in a terminal to open that folder here. Open terminals need to be opened again.",
    ),
    (Entry::StartMenu, "Shortcut in the Start menu", ""),
    (Entry::Desktop, "Shortcut on the desktop", ""),
    (
        Entry::Autostart,
        "Start with Windows",
        "Crafter waits in the tray. No agent starts by itself.",
    ),
];

#[derive(Default)]
struct State {
    saved: String,
    plan: Option<Plan>,
    looser_too: bool,
    prepared: bool,
}

pub(crate) struct Comforts {
    paths: Paths,
    windows: Integration,
    state: Mutex<State>,
}

fn row(kind: &str, id: &str, name: &str, note: &str, value: &str) -> Value {
    crate::sheet::line("folders", kind, id, name, note, value)
}

impl Comforts {
    pub(crate) fn new(paths: Paths) -> Self {
        Self {
            paths,
            windows: Integration::new(std::env::current_exe().unwrap_or_default()),
            state: Mutex::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn knows(id: &str) -> bool {
        ["win-", "backup-"]
            .iter()
            .any(|start| id.starts_with(start))
    }

    pub(crate) fn rows(&self) -> Vec<Value> {
        let mut rows: Vec<_> = ENTRIES
            .iter()
            .map(|(entry, name, note)| {
                let on = self.windows.is_on(*entry).to_string();
                row("switch", &format!("win-{}", entry.id()), name, note, &on)
            })
            .collect();
        let note = "Makes the right-click entry, the command and the Start menu shortcut again, \
            for example after Crafter's folder has moved.";
        rows.push(row("button", "win-repair", "Repair", note, "Repair"));
        let state = self.state();
        let note = "Settings, shortcuts, Launch items and zones in one file in your Documents. \
            Keys and passwords are not in it.";
        let note = match state.saved.as_str() {
            "" => note.to_owned(),
            saved => format!("Saved as {saved}"),
        };
        rows.push(row(
            "button",
            "backup-save",
            "Backup",
            &note,
            "Save a backup",
        ));
        let note = "The path of a backup. Crafter shows what would change first.";
        rows.push(row("field", "backup-check", "Restore", note, ""));
        if let Some(plan) = &state.plan {
            let changes = match plan.changes.is_empty() {
                true => "Nothing. It is the same as now.".to_owned(),
                false => plan.changes.join("\n"),
            };
            rows.push(row(
                "info",
                "backup-changes",
                "What would change",
                &changes,
                "",
            ));
            if !plan.looser.is_empty() {
                let note = format!("Agents could do more in: {}", plan.looser.join(", "));
                let on = state.looser_too.to_string();
                rows.push(row(
                    "switch",
                    "backup-looser",
                    "Take the looser zones too",
                    &note,
                    &on,
                ));
            }
            if !plan.changes.is_empty() {
                let note = "What you have now is kept as before-restore.json.";
                rows.push(row(
                    "button",
                    "backup-restore",
                    "Restore",
                    note,
                    "At the next start",
                ));
            }
        }
        if state.prepared {
            let note = "Close Crafter and open it again. Then the backup counts.";
            rows.push(row("info", "backup-ready", "Restore is ready", note, ""));
        }
        rows
    }

    pub(crate) fn act(&self, id: &str, value: &str, memory: Option<&Memory>) -> Result<()> {
        if let Some(entry) = id.strip_prefix("win-").and_then(Entry::of) {
            return self.windows.set(entry, value == "true");
        }
        match id {
            "win-repair" => self.windows.repair()?,
            "backup-save" => {
                let folder = crafter_config::documents()
                    .ok_or_else(|| CrafterError::app("Windows names no Documents folder."))?
                    .join("Crafter backups");
                let path = backup::save(&self.paths, memory, &folder)?;
                self.state().saved = path.display().to_string();
            }
            "backup-check" => {
                let plan = backup::plan(&self.paths, Path::new(value.trim().trim_matches('"')))?;
                let mut state = self.state();
                (state.plan, state.looser_too, state.prepared) = (Some(plan), false, false);
            }
            "backup-looser" => self.state().looser_too = value == "true",
            "backup-restore" => {
                let mut state = self.state();
                let plan = state.plan.take();
                let plan = plan.ok_or_else(|| CrafterError::app("Choose a backup first."))?;
                plan.prepare(&self.paths, state.looser_too)?;
                state.prepared = true;
            }
            _ => return Err(CrafterError::app("There is no such setting.")),
        }
        Ok(())
    }
}
