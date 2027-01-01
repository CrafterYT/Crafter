//! `keybinds.toml`: the shortcuts the user changed. All others have their default.

use std::collections::BTreeMap;
use std::path::PathBuf;

use crafter_core::launch::Shortcut;
use crafter_core::{CrafterError, Result};
use toml_edit::{Item, Table, value};

use crate::table::File;

pub(crate) struct Action {
    pub(crate) id: &'static str,
    pub(crate) name: &'static str,
    keys: &'static str,
    /// Works anywhere in Windows.
    pub(crate) global: bool,
}

const fn action(id: &'static str, name: &'static str, keys: &'static str) -> Action {
    Action {
        id,
        name,
        keys,
        global: false,
    }
}

/// Every action that exists. Later phases add theirs.
pub(crate) static ACTIONS: [Action; 24] = [
    action("search", "Command search", "Ctrl+K"),
    action("launch", "Launch", "Ctrl+Shift+L"),
    action("agents", "Other agents", "Ctrl+Shift+G"),
    action("open-folder", "Open a folder", "Ctrl+O"),
    action("sidebar", "Sidebar", "Ctrl+B"),
    action("target", "Assistant / Hive", "Ctrl+."),
    action("composer", "Message box", "Ctrl+L"),
    action("terminal", "Chat / Terminal", "Ctrl+T"),
    action("new-tab", "New terminal tab", "Ctrl+Shift+T"),
    action("waiting", "Oldest waiting card", "Ctrl+Shift+A"),
    action("settings", "Settings", "Ctrl+,"),
    Action {
        global: true,
        ..action("quick-bar", "Quick bar", "Ctrl+Alt+Space")
    },
    Action {
        global: true,
        ..action("stop-hand", "Stop the Hand", "Ctrl+Alt+Esc")
    },
    action("stop-all", "Stop all", "Ctrl+Shift+Backspace"),
    action("home", "Home", "Ctrl+1"),
    action("chat", "Chat", "Ctrl+2"),
    action("hive", "Hive", "Ctrl+3"),
    action("inbox", "Inbox", "Ctrl+4"),
    action("you", "You", "Ctrl+5"),
    action("playbooks", "Playbooks", "Ctrl+6"),
    action("schedule", "Schedule", "Ctrl+7"),
    action("journal", "Journal", "Ctrl+8"),
    action("vault", "Vault", "Ctrl+9"),
    action("zones", "Zones", "Ctrl+0"),
];

pub(crate) struct Keybinds {
    file: File,
    changed: BTreeMap<&'static str, Shortcut>,
}

impl Keybinds {
    pub(crate) fn open(path: PathBuf) -> (Self, Option<CrafterError>) {
        let (file, changed, problem) = File::open(path, |document| {
            let Some(table) = document.get("keys").and_then(Item::as_table_like) else {
                return Ok(BTreeMap::new());
            };
            let entries = table.iter().map(|(id, keys)| {
                let action = find(id)?;
                let keys: Shortcut = keys.as_str().unwrap_or_default().parse()?;
                match keys.problem() {
                    Some(problem) => Err(CrafterError::app(format!("{id}: {problem}"))),
                    None => Ok((action.id, keys)),
                }
            });
            entries.collect()
        });
        (Self { file, changed }, problem)
    }

    pub(crate) fn keys(&self, action: &Action) -> Option<Shortcut> {
        match self.changed.get(action.id) {
            Some(keys) => Some(keys.clone()),
            None => default_keys(action),
        }
    }

    /// `None` goes back to the default.
    pub(crate) fn set(&mut self, action: &'static Action, keys: Option<Shortcut>) -> Result<()> {
        let keys = keys.filter(|keys| default_keys(action).as_ref() != Some(keys));
        self.file.change(|document| {
            let table = document
                .entry("keys")
                .or_insert_with(|| Item::Table(Table::new()));
            match &keys {
                Some(keys) => table[action.id] = value(keys.to_string()),
                None => {
                    if let Some(table) = table.as_table_like_mut() {
                        table.remove(action.id);
                    }
                }
            }
        })?;
        match keys {
            Some(keys) => self.changed.insert(action.id, keys),
            None => self.changed.remove(action.id),
        };
        Ok(())
    }
}

pub(crate) fn default_keys(action: &Action) -> Option<Shortcut> {
    action.keys.parse().ok()
}

pub(crate) fn find(id: &str) -> Result<&'static Action> {
    ACTIONS
        .iter()
        .find(|action| action.id == id)
        .ok_or_else(|| CrafterError::app(format!("There is no action named \"{id}\".")))
}
