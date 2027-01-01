//! The user's own shells. No agent and no pipe message can reach them.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crafter_core::bus::EventBus;
use crafter_core::event::{Event, Fields};
use crafter_core::launch::LaunchItem;
use crafter_core::terminal::{ShellKind, Terminal};
use crafter_core::{CrafterError, Result};
use crafter_runtime::claude_code::Route;
use crafter_terminal::{Program, Tab};
use serde_json::json;
use ulid::Ulid;

/// Enough for a day's work, and it still fits a small PC.
const MAX_TABS: usize = 12;

struct Open {
    tab: Arc<Tab>,
    fields: Fields,
}

pub(crate) struct Terminals {
    bus: Arc<EventBus>,
    history: usize,
    claude: Option<PathBuf>,
    /// The model route for Claude Code tabs.
    route: Route,
    open: Mutex<BTreeMap<String, Open>>,
}

impl Terminals {
    pub(crate) fn new(
        bus: Arc<EventBus>,
        history: usize,
        claude: Option<PathBuf>,
        route: Route,
    ) -> Self {
        Self {
            bus,
            history,
            claude,
            route,
            open: Mutex::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, BTreeMap<String, Open>> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn find(&self, kind: ShellKind) -> Option<Program> {
        match kind {
            ShellKind::ClaudeCode => Some(Program {
                path: self.claude.clone()?,
                args: Vec::new(),
            }),
            kind => crafter_terminal::find(kind),
        }
    }

    /// The shells this PC has.
    pub(crate) fn shells(&self) -> Vec<&'static str> {
        let there = ShellKind::ALL
            .into_iter()
            .filter(|kind| self.find(*kind).is_some());
        there.map(ShellKind::id).collect()
    }

    pub(crate) fn open(self: &Arc<Self>, kind: ShellKind, project: Option<&str>) -> Result<()> {
        let program = self
            .find(kind)
            .ok_or_else(|| CrafterError::app(format!("{} is not installed.", kind.label())))?;
        let env = if kind == ShellKind::ClaudeCode {
            self.route.get()
        } else {
            Vec::new()
        };
        self.start(kind.label(), &program, project.unwrap_or_default(), &env)
    }

    /// A command of the Launch page.
    pub(crate) fn run(
        self: &Arc<Self>,
        item: &LaunchItem,
        path: PathBuf,
        args: Vec<String>,
    ) -> Result<()> {
        self.start(&item.name, &Program { path, args }, &item.folder, &[])
    }

    /// Without a folder that exists it starts in the user's own.
    fn start(
        self: &Arc<Self>,
        shell: &str,
        program: &Program,
        folder: &str,
        env: &[(String, String)],
    ) -> Result<()> {
        let folder = Some(PathBuf::from(folder)).filter(|folder| folder.is_dir());
        let home = || std::env::var_os("USERPROFILE").map(PathBuf::from);
        let folder = folder
            .or_else(home)
            .unwrap_or_else(|| PathBuf::from(r"C:\"));
        // Kept until the tab is in the list: a quick command can end before that.
        let mut all = self.lock();
        if all.len() >= MAX_TABS {
            return Err(CrafterError::app(format!(
                "{MAX_TABS} tabs are open. Close one first."
            )));
        }
        let id = Ulid::generate().to_string();
        let (tabs, about) = (Arc::downgrade(self), id.clone());
        let told = Box::new(move |title: Option<String>| {
            if let Some(tabs) = tabs.upgrade() {
                tabs.change(&about, title);
            }
        });
        let tab = Tab::open(program, &folder, env, self.history, told)
            .map_err(|e| CrafterError::app(format!("{shell} did not start.")).with_source(e))?;
        let fields = json!({
            "id": id,
            "title": shell,
            "shell": shell,
            "cwd": folder,
            "state": "running",
            "zonesApply": false,
        });
        let fields: Fields = fields.as_object().cloned().unwrap_or_default();
        let open = Open {
            tab: Arc::new(tab),
            fields: fields.clone(),
        };
        all.insert(id, open);
        self.bus.publish(None, Event::TerminalTab(fields));
        Ok(())
    }

    /// A new title, or `None` when the shell has ended.
    fn change(&self, id: &str, title: Option<String>) {
        let mut open = self.lock();
        let Some(open) = open.get_mut(id) else { return };
        match title {
            // The path of the program is no title.
            Some(title) if title.is_empty() || title.ends_with(".exe") => return,
            Some(title) => open.fields.insert("title".into(), title.into()),
            None => open.fields.insert("state".into(), "ended".into()),
        };
        self.bus
            .publish(None, Event::TerminalTab(open.fields.clone()));
    }

    pub(crate) fn close(&self, id: &str) {
        let closed = self.lock().remove(id);
        if let Some(Open { tab, mut fields }) = closed {
            // Ends the shell when the window has let go of it as well.
            tab.end();
            fields.insert("state".into(), "closed".into());
            self.bus.publish(None, Event::TerminalTab(fields));
        }
    }

    pub(crate) fn close_all(&self) {
        for open in std::mem::take(&mut *self.lock()).into_values() {
            open.tab.end();
        }
    }

    pub(crate) fn publish(&self) {
        for open in self.lock().values() {
            self.bus
                .publish(None, Event::TerminalTab(open.fields.clone()));
        }
    }

    pub(crate) fn get(&self, id: &str) -> Option<Arc<dyn Terminal>> {
        Some(self.lock().get(id)?.tab.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crafter_core::clock::SystemClock;

    #[test]
    fn a_quick_command_is_seen_to_end() {
        let bus = Arc::new(EventBus::new(Arc::new(SystemClock), 64));
        let mut events = bus.subscribe();
        let tabs = Arc::new(Terminals::new(bus, 100, None, Route::default()));
        let system = std::env::var_os("SystemRoot").unwrap();
        let program = Program {
            path: PathBuf::from(system).join(r"System32\whoami.exe"),
            args: Vec::new(),
        };
        tabs.start("Who", &program, r"C:\no such folder", &[])
            .unwrap();
        let ended = |events: &mut crafter_core::bus::Subscription| {
            std::iter::from_fn(|| events.try_recv())
                .flatten()
                .any(|e| matches!(&e.event, Event::TerminalTab(tab) if tab["state"] == "ended"))
        };
        let start = std::time::Instant::now();
        while !ended(&mut events) {
            assert!(start.elapsed().as_secs() < 10);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        // The tab stays, so the user can read what it said.
        let id = tabs.lock().keys().next().cloned().unwrap();
        tabs.close(&id);
        assert!(tabs.get(&id).is_none());
    }
}
