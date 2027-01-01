//! What is needed to go on with a run after Crafter was closed or crashed (build spec,
//! section 26.3). The file exists only while a run is not over.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::plan::Plan;
use crate::playbook::Play;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Point {
    pub n: u32,
    pub title: String,
    pub summary: String,
    pub next: String,
    pub path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Saved {
    pub number: u32,
    pub started: Timestamp,
    pub title: String,
    pub request: String,
    pub project: PathBuf,
    /// Set if a playbook was started.
    #[serde(default)]
    pub play: Option<Play>,
    /// Without steps until it may start.
    pub plan: Plan,
    /// The summaries of the steps that are over, by their index.
    pub results: BTreeMap<usize, String>,
    /// The last checkpoint of each step.
    pub points: BTreeMap<usize, Point>,
    pub checkpoints: u32,
    /// Files that changed since the last checkpoint.
    pub since: BTreeSet<String>,
}

/// Beside the file with the number of the last run.
fn file(state: &Path) -> PathBuf {
    state.with_extension("run.json")
}

impl Saved {
    pub fn read(state: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(file(state)).ok()?;
        serde_json::from_str(&text).ok()
    }

    pub fn write(&self, state: &Path) -> io::Result<()> {
        let (file, new) = (file(state), state.with_extension("run.new"));
        std::fs::write(&new, serde_json::to_vec(self)?)?;
        // Never half a file.
        std::fs::rename(new, file)
    }

    pub fn forget(state: &Path) {
        let _ = std::fs::remove_file(file(state));
    }
}
