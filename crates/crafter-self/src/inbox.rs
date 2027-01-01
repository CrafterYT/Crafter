//! Proposals and captures that wait for the user (build spec, sections 16.1 and 16.3).

use crafter_core::{CrafterError, Result};
use crafter_memory::{Field, Memory, Note, slug};

use crate::facts::{Source, add};

/// Folder and what the user calls it.
const KINDS: [(&str, &str); 4] = [
    ("Facts", "Fact"),
    ("Playbooks", "Playbook"),
    ("Rules", "Rule"),
    ("Skills", "Skill"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// Its note.
    pub path: String,
    pub kind: &'static str,
    pub title: String,
    pub why: String,
    /// `proposed` or `quarantined`.
    pub status: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capture {
    pub path: String,
    pub text: String,
    pub created: String,
}

/// The notes directly in a folder, by name. The folder's own list is not one of them.
pub fn notes(memory: &Memory, folder: &str) -> Vec<(String, Note)> {
    let files = std::fs::read_dir(memory.vault().join(folder));
    let names = files.into_iter().flatten().flatten();
    let mut names: Vec<_> = names
        .filter_map(|file| file.file_name().into_string().ok())
        .filter(|name| name.ends_with(".md") && !name.starts_with('_'))
        .collect();
    names.sort();
    let read = |name: &String| {
        let path = format!("{folder}/{name}");
        let note = memory.read(&path).ok()?;
        Some((path, note))
    };
    names.iter().filter_map(read).collect()
}

/// Also those in the folders right below.
pub fn notes_below(memory: &Memory, folder: &str) -> Vec<(String, Note)> {
    let mut all = notes(memory, folder);
    let inside = std::fs::read_dir(memory.vault().join(folder));
    for entry in inside.into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        // `.versions` and the like are not for the user.
        if !name.starts_with('.') && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            all.extend(notes(memory, &format!("{folder}/{name}")));
        }
    }
    all
}

/// What waits for a decision.
pub fn items(memory: &Memory) -> Vec<Item> {
    let mut items = Vec::new();
    for (folder, kind) in KINDS {
        let folder = memory.path(&format!("05-Inbox/Proposals/{folder}"));
        for (path, note) in notes(memory, &folder) {
            let status = note.text("status");
            if matches!(status, "proposed" | "quarantined") {
                items.push(Item {
                    path,
                    kind,
                    title: note.text("title").trim_start_matches("Rule: ").into(),
                    why: note.text("why").into(),
                    status: status.into(),
                    reason: note.text("reason").into(),
                });
            }
        }
    }
    items
}

pub fn captures(memory: &Memory) -> Vec<Capture> {
    let folder = memory.path("05-Inbox/Captures");
    let notes = notes(memory, &folder).into_iter().rev();
    notes
        .filter(|(_, note)| note.text("status") != "done")
        .map(|(path, note)| Capture {
            path,
            text: note.text("title").into(),
            created: note.text("created").into(),
        })
        .collect()
}

/// It is dealt with. The note stays.
pub fn settle_capture(memory: &Memory, path: &str) -> Result<String> {
    let mut note = memory.read(path)?;
    note.set("status", Field::Text("done".into()));
    memory.save(path, &note)?;
    Ok(note.body.trim().to_owned())
}

/// A fact that the user did not say directly. With a `reason` it can only be rejected.
pub fn propose_fact(
    memory: &Memory,
    section: &str,
    text: &str,
    why: &str,
    reason: Option<&str>,
) -> Result<()> {
    let status = if reason.is_some() {
        "quarantined"
    } else {
        "proposed"
    };
    let note = Note::new("proposal", text, text)
        .with("status", status)
        .with("section", section)
        .with("why", why)
        .with("reason", reason.unwrap_or_default());
    let path = memory.path(&format!("05-Inbox/Proposals/Facts/{}.md", slug(text)));
    // What was rejected once is not asked again.
    if memory.read(&path).is_ok() {
        return Ok(());
    }
    memory.save(&path, &note).map(drop)
}

/// The user accepts or rejects. Returns the note that came out of it.
pub fn decide(memory: &Memory, path: &str, accept: bool) -> Result<Option<String>> {
    let mut note = memory.read(path)?;
    let over = || CrafterError::app("This was decided already.");
    let status = note.text("status").to_owned();
    if !matches!(status.as_str(), "proposed" | "quarantined") {
        return Err(over());
    }
    if accept && status == "quarantined" {
        let why = "This did not come from you, so it can only be rejected.";
        return Err(CrafterError::app(why));
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    let folder = path.rsplit('/').nth(1).unwrap_or_default();
    let made = match folder {
        _ if !accept => None,
        "Facts" => {
            add(
                memory,
                note.text("section"),
                note.text("title"),
                &Source::Note(path),
            )?;
            None
        }
        "Rules" => {
            let rule = Note::new("rule", note.text("title"), note.text("summary"))
                .with("status", "active")
                .with("source", &format!("[[{}]]", path.trim_end_matches(".md")))
                .with_body(note.body.clone());
            let target = memory.path(&format!("00-System/Rules/standing/{name}"));
            memory.save(&target, &rule)?;
            Some(target)
        }
        "Playbooks" => {
            let mut playbook = note.clone();
            playbook.set("type", Field::Text("playbook".into()));
            playbook.set("status", Field::Text("active".into()));
            let area = slug(note.text("area"));
            let target = memory.path(&format!("08-Playbooks/{area}/{name}"));
            memory.save(&target, &playbook)?;
            Some(target)
        }
        // Where it goes is chosen in Settings, Claude extensions.
        _ => None,
    };
    let status = if accept { "accepted" } else { "rejected" };
    note.set("status", Field::Text(status.into()));
    memory.save(path, &note)?;
    Ok(made)
}
