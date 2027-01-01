//! The connected vault, if there is one, shared by commands and questions.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crafter_config::{Paths, Settings, set_setting};
use crafter_core::bus::EventBus;
use crafter_core::event::Event;
use crafter_core::vault::{Answer, Query, VaultStatus};
use crafter_core::zones::Zones;
use crafter_core::{CrafterError, Result};
use crafter_memory::{Indexer, Memory, Options, plan};

struct Open {
    memory: Arc<Memory>,
    indexer: Indexer,
}

#[derive(Default)]
struct State {
    path: PathBuf,
    id: String,
    open: Option<Open>,
    problem: Option<String>,
}

pub(crate) struct Vault {
    bus: Arc<EventBus>,
    settings: PathBuf,
    index: PathBuf,
    subtree: String,
    max_file_bytes: u64,
    reconcile: Duration,
    /// While requests go to a gateway, agents see nothing about the user (build spec,
    /// section 10.5).
    withhold: AtomicBool,
    state: Mutex<State>,
}

impl Vault {
    /// Opens the vault of the settings. A problem with it is shown, not returned, because
    /// Crafter works without one.
    pub(crate) fn start(settings: &Settings, paths: &Paths, bus: Arc<EventBus>) -> Self {
        let vault = Self {
            bus,
            settings: paths.settings(),
            index: paths.index(),
            subtree: settings.vault.subtree.clone(),
            max_file_bytes: settings.index.max_file_bytes,
            reconcile: Duration::from_secs(60 * u64::from(settings.limits().reconcile_minutes)),
            withhold: AtomicBool::new(false),
            state: Mutex::default(),
        };
        let mut state = vault.state();
        state.path = settings.vault.path.clone();
        state.id = settings.vault.id.clone();
        if !state.path.as_os_str().is_empty() {
            vault.reopen(&mut state);
        }
        drop(state);
        vault
    }

    /// For a session that must not see one.
    pub(crate) fn none(bus: Arc<EventBus>) -> Self {
        Self {
            bus,
            settings: PathBuf::new(),
            index: PathBuf::new(),
            subtree: String::new(),
            max_file_bytes: 0,
            reconcile: Duration::MAX,
            withhold: AtomicBool::new(false),
            state: Mutex::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn options(&self, vault: &Path, id: &str) -> Options {
        Options {
            vault: vault.to_owned(),
            subtree: self.subtree.clone(),
            id: id.to_owned(),
            index: self.index.clone(),
            max_file_bytes: self.max_file_bytes,
        }
    }

    fn reopen(&self, state: &mut State) {
        let options = self.options(&state.path, &state.id);
        let opened = Memory::open(options, self.bus.clone()).and_then(|m| self.watch(m));
        match opened {
            Ok(open) => state.open = Some(open),
            Err(error) => {
                tracing::warn!(%error, "vault not opened");
                state.problem = Some(error.to_string());
            }
        }
    }

    fn watch(&self, memory: Memory) -> Result<Open> {
        let memory = Arc::new(memory);
        let indexer = Indexer::start(memory.clone(), self.reconcile)?;
        Ok(Open { memory, indexer })
    }

    pub(crate) fn status(&self) -> VaultStatus {
        let state = self.state();
        match &state.open {
            Some(open) => open.memory.status(),
            None => VaultStatus {
                path: state.path.display().to_string(),
                subtree: self.subtree.clone(),
                problem: state.problem.clone(),
                ..VaultStatus::default()
            },
        }
    }

    pub(crate) fn connect(&self, path: &str, adopt: bool) -> Result<()> {
        let mut state = self.state();
        let path = PathBuf::from(path.trim());
        // The same vault again keeps its id, so that a stranger's marker is noticed.
        let id = if path == state.path {
            state.id.clone()
        } else {
            String::new()
        };
        plan(&path, &self.subtree, &id)?;
        // Two of them must not use the index at the same time.
        state.open = None;
        let connected = Memory::connect(self.options(&path, &id), adopt, self.bus.clone())
            .and_then(|(memory, id)| {
                let folder = path.display().to_string();
                set_setting(&self.settings, ["vault", "path"], folder)?;
                set_setting(&self.settings, ["vault", "id"], id.as_str())?;
                Ok((self.watch(memory)?, id))
            });
        let done = match connected {
            Ok((open, id)) => {
                *state = State {
                    path,
                    id,
                    open: Some(open),
                    problem: None,
                };
                Ok(())
            }
            Err(error) => {
                if !state.path.as_os_str().is_empty() {
                    self.reopen(&mut state);
                }
                Err(error)
            }
        };
        drop(state);
        self.bus.publish(None, Event::VaultStatus(self.status()));
        done
    }

    pub(crate) fn rebuild(&self) -> Result<()> {
        match &self.state().open {
            Some(open) => {
                open.indexer.rebuild();
                Ok(())
            }
            None => Err(missing()),
        }
    }

    pub(crate) fn ask(&self, query: Query) -> Result<Answer> {
        if let Query::Plan(folder) = &query {
            let state = self.state();
            let id = if *folder == state.path {
                state.id.as_str()
            } else {
                ""
            };
            return plan(folder, &self.subtree, id).map(Answer::Plan);
        }
        let memory = self.memory().ok_or_else(missing)?;
        match query {
            Query::Folder(path) => memory.folder(&path),
            Query::Search(text) => memory.search(&text),
            Query::Note(name) => memory.view(&name).map(|note| Answer::Note(Box::new(note))),
            Query::Plan(_) | Query::Places(_) | Query::Place(_) | Query::RawOutput(_) => {
                Err(missing())
            }
        }
    }

    pub(crate) fn bus(&self) -> &EventBus {
        &self.bus
    }

    pub(crate) fn withhold(&self, on: bool) {
        self.withhold.store(on, Ordering::Release);
    }

    pub(crate) fn is_withholding(&self) -> bool {
        self.withhold.load(Ordering::Acquire)
    }

    /// Whether agents may not see this note now.
    pub(crate) fn is_withheld(&self, path: &str) -> bool {
        const PERSONAL: [&str; 4] = [
            "01-Memory/Self",
            "06-Journal",
            "07-Conversations",
            "09-Schedule",
        ];
        let path = path.replace('\\', "/");
        let inside = path.strip_prefix(&format!("{}/", self.subtree));
        self.withhold.load(Ordering::Acquire)
            && PERSONAL
                .iter()
                .any(|folder| inside.unwrap_or(&path).starts_with(folder))
    }

    /// `None` while no vault is connected.
    pub(crate) fn memory(&self) -> Option<Arc<Memory>> {
        self.state().open.as_ref().map(|open| open.memory.clone())
    }

    /// The file that says whose folder it is.
    pub(crate) fn marker(&self) -> PathBuf {
        let state = self.state();
        state.path.join(&self.subtree).join(crafter_memory::MARKER)
    }

    /// Repeats the zones as notes. Without a vault there is nothing to do.
    pub(crate) fn mirror(&self, zones: &Zones) {
        let Some(memory) = self.memory() else { return };
        for (path, note) in crate::zones::notes(zones) {
            if let Err(error) = memory.save(&memory.path(path), &note) {
                tracing::warn!(%error, "zones not written to the vault");
            }
        }
    }

    /// Ends the thread that watches the notes.
    pub(crate) fn close(&self) {
        self.state().open = None;
    }
}

fn missing() -> CrafterError {
    CrafterError::app("No vault is connected. Choose one on the Vault page.")
}
