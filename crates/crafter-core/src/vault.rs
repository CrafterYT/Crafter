//! What the window and the agents ask the vault, and what they get back.
//! Paths are inside the vault, with `/`, for example `Hive/01-Memory/Self/style.md`.

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::ids::SessionId;
use crate::zones::ZonedPath;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VaultCommand {
    /// Uses this folder as the vault and creates what is missing in Crafter's own folder.
    /// `adopt` takes over a folder of that name that Crafter did not create.
    Connect { path: String, adopt: bool },
    /// Forgets the index and reads every note again. The notes stay as they are.
    RebuildIndex,
}

/// A question that changes nothing, about the vault or the zones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Query {
    /// What connecting this folder would do.
    Plan(PathBuf),
    Folder(String),
    Search(String),
    /// A note by its path, or by what a wikilink calls it.
    Note(String),
    /// The folders in a folder with their zones. The drives for "".
    Places(String),
    /// The zone of a path that the user typed or chose.
    Place(String),
    /// The newest lines of a session, as the runtime wrote them.
    RawOutput(SessionId),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    Plan(VaultPlan),
    Folder(Vec<Entry>),
    Search { hits: Vec<Hit>, took: Duration },
    Note(Box<NoteView>),
    Places(Vec<ZonedPath>),
    Place(ZonedPath),
    Text(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    /// Nothing is there yet.
    Nobody,
    Crafter,
    /// A folder with the same name but without Crafter's marker, or with another one's.
    SomeoneElse,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultPlan {
    /// Crafter's own folder.
    pub folder: PathBuf,
    pub owner: Owner,
    /// Obsidian has opened this folder before.
    pub obsidian: bool,
    /// Folders that would be created, inside the vault.
    pub creates: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub name: String,
    /// The type of the note. Empty for a folder.
    pub kind: String,
    /// Notes in the folder and everything below it.
    pub notes: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub path: String,
    pub title: String,
    pub summary: String,
    pub kind: String,
    pub score: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteView {
    pub path: String,
    pub title: String,
    pub kind: String,
    pub status: String,
    pub summary: String,
    pub tags: Vec<String>,
    /// Markdown.
    pub body: String,
    /// Crafter wanted to change this note after the user had edited it.
    pub proposal: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultStatus {
    /// Empty while no vault is connected.
    pub path: String,
    pub subtree: String,
    pub notes: u32,
    pub indexing: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}
