//! Which folder is Crafter's own, and what is in it at the start.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crafter_core::vault::{Owner, VaultPlan};
use crafter_core::{CrafterError, ErrorClass, Result};
use serde::{Deserialize, Serialize};

pub const MARKER: &str = ".crafter-vault.json";
const SCHEMA: u32 = 1;

/// Folder, title and what it is for.
pub(crate) const LAYOUT: [(&str, &str, &str); 27] = [
    ("", "Hive", "Everything Crafter remembers, as plain notes."),
    (
        "00-System",
        "System",
        "How Crafter works: rules, roles, zones and connections.",
    ),
    ("00-System/Rules", "Rules", "Rules every agent follows."),
    (
        "00-System/Rules/standing",
        "Standing rules",
        "Rules that came out of repeated lessons.",
    ),
    (
        "00-System/Roles",
        "Roles",
        "What each kind of agent is for.",
    ),
    (
        "00-System/Zones",
        "Zones",
        "Where agents may read and write.",
    ),
    (
        "00-System/Connections",
        "Connections",
        "Services Crafter is connected to.",
    ),
    (
        "00-System/Runtime",
        "Runtime",
        "The Claude Code that runs the agents.",
    ),
    ("01-Memory", "Memory", "What Crafter has learned."),
    (
        "01-Memory/Self",
        "Self",
        "What you told Crafter about yourself.",
    ),
    ("01-Memory/Facts", "Facts", "Facts about your world."),
    (
        "01-Memory/Lessons",
        "Lessons",
        "Mistakes and how they were fixed.",
    ),
    (
        "01-Memory/Decisions",
        "Decisions",
        "Choices and why they were made.",
    ),
    (
        "01-Memory/Preferences",
        "Preferences",
        "How you like things done.",
    ),
    (
        "02-Projects",
        "Projects",
        "Tasks, checkpoints and reports of each project.",
    ),
    ("03-Agents", "Agents", "Profiles and logs of the agents."),
    ("04-Runs", "Runs", "What happened in each run."),
    (
        "05-Inbox",
        "Inbox",
        "Captures and proposals waiting for you.",
    ),
    (
        "05-Inbox/Captures",
        "Captures",
        "Quick notes to sort later.",
    ),
    (
        "05-Inbox/Proposals",
        "Proposals",
        "Changes Crafter suggests. Nothing here is used before you accept it.",
    ),
    ("06-Journal", "Journal", "What you worked on, day by day."),
    ("06-Journal/Weekly", "Weeks", "A summary of each week."),
    (
        "07-Conversations",
        "Conversations",
        "Talks with your assistant.",
    ),
    ("08-Playbooks", "Playbooks", "Saved ways of doing things."),
    (
        "09-Schedule",
        "Schedule",
        "Jobs that run by themselves, and their results.",
    ),
    (
        "09-Schedule/Briefs",
        "Briefs",
        "Morning and evening briefs.",
    ),
    (
        "99-Trash",
        "Trash",
        "Files agents deleted. Emptied after some weeks.",
    ),
];

/// Name, title, summary and text of the rules in `00-System/Rules`.
pub(crate) const RULES: [(&str, &str, &str, &str); 3] = [
    (
        "writing-notes",
        "Writing notes",
        "Every note starts with a type, a title and a summary that stands on its own.",
        "- The summary is one or two sentences for someone who will not open the note.\n- One subject for each note. Link to others with wikilinks.\n- Never write passwords, keys, tokens or codes into a note.\n- A note a person has edited is never overwritten. Write a proposal beside it.\n",
    ),
    (
        "token-budget",
        "Token budget",
        "Search first, read the smallest piece that answers the question, stop at the budget.",
        "- Look in memory before planning.\n- Read an outline or one section, not a whole file.\n- Do not read a file again that has not changed.\n- At the budget, write a checkpoint and stop.\n",
    ),
    (
        "error-handling",
        "Error handling",
        "Write down what failed and why. Never repeat the same step hoping for another result.",
        "- Say plainly what failed, with the error text.\n- Change something before trying again.\n- Write a checkpoint at every error.\n- A fix that was checked becomes a lesson.\n",
    ),
];

#[derive(Debug, Serialize, Deserialize)]
struct Marker {
    vault_id: String,
    schema_version: u32,
    created_at: String,
    app_version: String,
}

/// Looks at a folder without changing it.
pub fn plan(vault: &Path, subtree: &str, id: &str) -> Result<VaultPlan> {
    if !vault.is_absolute() || !vault.is_dir() {
        return Err(CrafterError::app(format!(
            "There is no folder {}.",
            vault.display()
        )));
    }
    let folder = vault.join(subtree);
    let missing = |(path, ..): &(&str, _, _)| !folder.join(path).is_dir();
    let creates = LAYOUT.iter().copied().filter(missing);
    Ok(VaultPlan {
        owner: owner(&folder, id)?,
        obsidian: vault.join(".obsidian").is_dir(),
        creates: creates.map(|(path, ..)| join(subtree, path)).collect(),
        folder,
    })
}

pub(crate) fn join(folder: &str, name: &str) -> String {
    match (folder, name) {
        ("", path) | (path, "") => path.to_owned(),
        _ => format!("{folder}/{name}"),
    }
}

/// An empty `id` accepts every marker: this Crafter has not met a vault yet.
fn owner(folder: &Path, id: &str) -> Result<Owner> {
    if !folder.exists() {
        return Ok(Owner::Nobody);
    }
    let marker = read_marker(folder)?;
    Ok(match marker {
        Some(marker) if id.is_empty() || marker.vault_id == id => Owner::Crafter,
        _ => Owner::SomeoneElse,
    })
}

fn read_marker(folder: &Path) -> Result<Option<Marker>> {
    let path = folder.join(MARKER);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(unusable(&path, "cannot be read").with_source(e)),
    };
    let marker: Marker =
        serde_json::from_str(&text).map_err(|e| unusable(&path, "is damaged").with_source(e))?;
    if marker.schema_version > SCHEMA {
        return Err(unusable(&path, "was made by a newer Crafter"));
    }
    Ok(Some(marker))
}

fn unusable(path: &Path, reason: &str) -> CrafterError {
    CrafterError::app(format!("{} {reason}.", path.display()))
}

/// The folder of a vault Crafter may write to, or why it may not.
pub(crate) fn open(vault: &Path, subtree: &str, id: &str) -> Result<PathBuf> {
    let folder = vault.join(subtree);
    match owner(&folder, id)? {
        Owner::Crafter => Ok(folder),
        Owner::Nobody => Err(CrafterError::app(format!(
            "Your vault is not where it was: {} is missing. Notes are not saved until you connect it again.",
            folder.display()
        ))),
        Owner::SomeoneElse => Err(CrafterError::new(
            ErrorClass::PermissionDenied,
            format!(
                "{} is not marked as Crafter's own. Connect the vault again to continue.",
                folder.display()
            ),
        )),
    }
}

/// Marks the folder as Crafter's own and returns the id of the vault.
pub(crate) fn claim(vault: &Path, subtree: &str, id: &str, adopt: bool) -> Result<String> {
    let folder = vault.join(subtree);
    let known = match owner(&folder, id)? {
        Owner::Crafter => read_marker(&folder)?,
        // Taking over a folder another Crafter made keeps its marker, so both agree.
        Owner::SomeoneElse if adopt => read_marker(&folder)?,
        Owner::SomeoneElse => {
            return Err(CrafterError::new(
                ErrorClass::PermissionDenied,
                format!(
                    "{} exists already and was not made by this Crafter.",
                    folder.display()
                ),
            ));
        }
        Owner::Nobody => None,
    };
    let refused = |e: std::io::Error| {
        CrafterError::app(format!("Crafter cannot write to {}.", folder.display())).with_source(e)
    };
    fs::create_dir_all(&folder).map_err(refused)?;
    if let Some(marker) = known {
        let probe = folder.join(".crafter-probe");
        fs::write(&probe, "").map_err(refused)?;
        fs::remove_file(&probe).map_err(refused)?;
        return Ok(marker.vault_id);
    }
    let marker = Marker {
        vault_id: ulid::Ulid::generate().to_string(),
        schema_version: SCHEMA,
        created_at: crate::memory::now(),
        app_version: env!("CARGO_PKG_VERSION").into(),
    };
    let text = serde_json::to_string_pretty(&marker)
        .map_err(|e| CrafterError::app("The vault marker cannot be written.").with_source(e))?;
    crate::writer::replace(&folder.join(MARKER), &text).map_err(refused)?;
    Ok(marker.vault_id)
}
