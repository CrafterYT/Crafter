use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use crafter_config::{read_document, write_document};
use crafter_core::{CrafterError, Result};
use serde::{Deserialize, Serialize};

use crate::{Kind, find};

/// An agent that the user has set up. The ones that are not here are off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Known {
    pub id: String,
    /// King may give it work, with a yes each time.
    pub control: bool,
    /// The user's own command, or where the program is if Windows does not find it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub command: Vec<String>,
    /// Where its sessions are, if not at the usual place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<PathBuf>,
}

impl Known {
    pub fn sessions(&self) -> Option<PathBuf> {
        let usual = || Kind::of(&self.id)?.folder();
        self.folder.clone().or_else(usual)
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    agent: Vec<Known>,
}

pub struct Registry {
    path: PathBuf,
    known: Mutex<Vec<Known>>,
}

fn read(path: &std::path::Path) -> Result<Vec<Known>> {
    let text = read_document(path)?.to_string();
    let file: File = toml_edit::de::from_str(&text).map_err(|e| {
        CrafterError::app(format!("other-agents.toml is not right: {}", e.message()))
    })?;
    Ok(file.agent)
}

impl Registry {
    /// A broken file leaves all of them off.
    pub fn open(path: PathBuf) -> (Self, Option<CrafterError>) {
        let (known, problem) = match read(&path) {
            Ok(known) => (known, None),
            Err(error) => (Vec::new(), Some(error)),
        };
        let known = Mutex::new(known);
        (Self { path, known }, problem)
    }

    pub fn all(&self) -> Vec<Known> {
        let known = self.known.lock();
        known.unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn get(&self, id: &str) -> Option<Known> {
        self.all().into_iter().find(|known| known.id == id)
    }

    /// Whether King may give it work.
    pub fn works(&self, id: &str) -> bool {
        self.get(id).is_some_and(|known| known.control)
    }

    pub fn program(&self, id: &str) -> Option<PathBuf> {
        let kind = Kind::of(id)?;
        let own = self
            .get(id)
            .and_then(|known| known.command.first().cloned());
        find(own.as_deref().unwrap_or(kind.program))
    }

    fn save(&self, change: impl FnOnce(&mut Vec<Known>)) -> Result<()> {
        // A broken file is the user's to repair.
        read(&self.path)?;
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        let mut new = known.clone();
        change(&mut new);
        let file = File { agent: new };
        let document = toml_edit::ser::to_document(&file)
            .map_err(|e| CrafterError::app("This cannot be saved.").with_source(e))?;
        write_document(&self.path, &document)?;
        *known = file.agent;
        Ok(())
    }

    pub fn set_up(&self, new: Known) -> Result<()> {
        let kind = Kind::of(&new.id).filter(|kind| kind.supported);
        let kind = kind.ok_or_else(|| CrafterError::app("Crafter does not support it yet."))?;
        let program = new.command.first().map_or(kind.program, String::as_str);
        if find(program).is_none() {
            let text = format!("{} was not found on this PC.", kind.label);
            return Err(CrafterError::app(text));
        }
        self.save(|known| {
            known.retain(|one| one.id != new.id);
            known.push(new);
        })
    }

    pub fn turn_off(&self, id: &str) -> Result<()> {
        self.save(|known| known.retain(|one| one.id != id))
    }
}
