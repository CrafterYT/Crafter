//! Keeps Launch items, shortcuts and folders, and carries out what the user asks for.

use std::collections::BTreeMap;
use std::sync::Arc;

use crafter_config::Paths;
use crafter_core::board::fields;
use crafter_core::event::{Event, Fields, ShowWhat};
use crafter_core::launch::{LaunchCommand, LaunchItem, LaunchKind, Shortcut};
use crafter_core::{CrafterError, Result};
use serde_json::json;
use toml_edit::{Array, ArrayOfTables, DocumentMut, Item, Table, value};
use ulid::Ulid;

use crate::desktop::Desktop;
use crate::folders::{self, Folders};
use crate::keybinds::{ACTIONS, Action, Keybinds, default_keys, find};
use crate::table::File;

const MAX_NAME: usize = 60;

pub struct Launchpad {
    file: File,
    items: Vec<LaunchItem>,
    keybinds: Keybinds,
    folders: Folders,
    /// Shortcuts that should work anywhere but do not, and why.
    refused: BTreeMap<String, String>,
    desktop: Arc<dyn Desktop>,
}

/// Opens things after the answer. It may take a while, so it must not hold up other commands.
pub type Work = Box<dyn FnOnce() -> Result<()> + Send>;

#[derive(Default)]
pub struct Outcome {
    pub events: Vec<Event>,
    pub work: Option<Work>,
}

impl From<Vec<Event>> for Outcome {
    fn from(events: Vec<Event>) -> Self {
        Self { events, work: None }
    }
}

impl Launchpad {
    /// Reads the files and registers the shortcuts that work anywhere. Returns which
    /// files could not be read; everything else works.
    pub fn open(paths: &Paths, desktop: Arc<dyn Desktop>) -> (Self, Vec<CrafterError>) {
        let (file, items, launch_problem) = File::open(paths.launch(), |document| {
            let list = document.get("item").and_then(Item::as_array_of_tables);
            let tables = list.into_iter().flatten();
            let items = tables.map(|table| {
                let item: LaunchItem =
                    toml_edit::de::from_document(DocumentMut::from(table.clone()))
                        .map_err(|e| CrafterError::app(e.message().to_owned()))?;
                check(&item).map(|()| item)
            });
            items.collect::<Result<Vec<_>>>()
        });
        let (keybinds, keys_problem) = Keybinds::open(paths.keybinds());
        let (folders, folders_problem) = Folders::open(paths.recent_folders());
        let mut pad = Self {
            file,
            items,
            keybinds,
            folders,
            refused: BTreeMap::new(),
            desktop,
        };
        for (owner, keys) in pad.global_keys() {
            if let Err(error) = pad.desktop.set_hotkey(&owner, Some(&keys)) {
                tracing::warn!(owner, %error, "shortcut not available");
                pad.refused.insert(owner, error.to_string());
            }
        }
        let problems = [launch_problem, keys_problem, folders_problem]
            .into_iter()
            .flatten()
            .collect();
        (pad, problems)
    }

    /// The parts of `state.load` this knows about.
    pub fn state(&self) -> Fields {
        fields(json!({
            "launch": self.items.iter().map(|item| self.launch_item(item)).collect::<Vec<_>>(),
            "keybinds": ACTIONS.iter().map(|a| self.keybind(a)).collect::<Vec<_>>(),
            "recents": self.folders.recent,
            "project": self.folders.project,
        }))
    }

    pub fn project(&self) -> Option<&str> {
        self.folders.project.as_deref()
    }

    pub fn handle(&mut self, command: LaunchCommand) -> Result<Outcome> {
        match command {
            LaunchCommand::Save(item) => self.save(item).map(Outcome::from),
            LaunchCommand::Remove(id) => self.remove(&id).map(Outcome::from),
            LaunchCommand::Run(id) => self.run(&id),
            LaunchCommand::Reveal(id) => {
                let target = self.item(&id)?.target.clone();
                self.desktop.reveal(&target)?;
                Ok(Outcome::default())
            }
            LaunchCommand::OpenWebsite(address) => {
                let item = LaunchItem {
                    id: String::new(),
                    kind: LaunchKind::Website,
                    name: "Link".into(),
                    target: address,
                    folder: String::new(),
                    ask: false,
                    items: Vec::new(),
                    keys: String::new(),
                    global: false,
                };
                check(&item)?;
                let desktop = self.desktop.clone();
                Ok(Outcome {
                    work: Some(Box::new(move || desktop.open(&item))),
                    ..Outcome::default()
                })
            }
            LaunchCommand::SetKeys {
                owner,
                keys,
                global,
            } => self.set_keys(&owner, &keys, global).map(Outcome::from),
            LaunchCommand::ResetKeys(action) => self.reset(action.as_deref()).map(Outcome::from),
            LaunchCommand::OpenFolder(path) => self.open_folder(&path).map(Outcome::from),
            LaunchCommand::Pressed(owner) if owner == "quick-bar" => Ok(vec![Event::AppShow {
                what: ShowWhat::Quick,
            }]
            .into()),
            LaunchCommand::Pressed(owner) => self.run(&owner),
        }
    }

    fn item(&self, id: &str) -> Result<&LaunchItem> {
        self.items
            .iter()
            .find(|item| item.id == id)
            .ok_or_else(|| CrafterError::app("That Launch item is gone."))
    }

    fn save(&mut self, mut item: LaunchItem) -> Result<Vec<Event>> {
        item.name = item.name.trim().to_owned();
        item.target = item.target.trim().to_owned();
        if item.kind == LaunchKind::Website && !item.target.contains("://") {
            item.target.insert_str(0, "https://");
        }
        check(&item)?;
        let known = |id| self.item(id).is_ok_and(|i| i.kind != LaunchKind::Workspace);
        if !item.items.iter().all(|id| known(id)) {
            return Err(CrafterError::app("Something in this workspace is gone."));
        }
        if item.kind == LaunchKind::Folder {
            item.target = folders::check(&item.target)?;
        }
        let mut items = self.items.clone();
        match items.iter_mut().find(|old| old.id == item.id) {
            Some(old) => {
                // Shortcuts have a command of their own, which checks for clashes.
                (item.keys, item.global) = (old.keys.clone(), old.global);
                *old = item.clone();
            }
            None => {
                item.id = Ulid::generate().to_string();
                (item.keys, item.global) = (String::new(), false);
                items.push(item.clone());
            }
        }
        self.store(items)?;
        Ok(vec![Event::LaunchUpsert(self.launch_item(&item))])
    }

    fn remove(&mut self, id: &str) -> Result<Vec<Event>> {
        let gone = self.item(id)?.clone();
        let mut items = self.items.clone();
        items.retain(|item| item.id != id);
        let mut events = vec![Event::LaunchRemove { id: id.to_owned() }];
        for workspace in &mut items {
            let before = workspace.items.len();
            workspace.items.retain(|inside| inside != id);
            if workspace.items.len() != before {
                events.push(Event::LaunchUpsert(self.launch_item(workspace)));
            }
        }
        self.store(items)?;
        if gone.global {
            self.desktop.set_hotkey(id, None)?;
            self.refused.remove(id);
        }
        Ok(events)
    }

    fn run(&mut self, id: &str) -> Result<Outcome> {
        let item = self.item(id)?;
        let is_workspace = item.kind == LaunchKind::Workspace;
        let wanted: Vec<LaunchItem> = if is_workspace {
            let inside = item.items.iter().filter_map(|id| self.item(id).ok());
            inside.cloned().collect()
        } else {
            vec![item.clone()]
        };
        let mut outcome = Outcome::default();
        let mut failed = Vec::new();
        let (folders, mut others): (Vec<_>, Vec<_>) = wanted
            .into_iter()
            .partition(|item| item.kind == LaunchKind::Folder);
        for item in folders {
            match self.open_folder(&item.target) {
                Ok(events) => outcome.events.extend(events),
                Err(error) if !is_workspace => return Err(error),
                Err(error) => failed.push(format!("{} ({error})", item.name)),
            }
        }
        for item in &mut others {
            if item.kind == LaunchKind::Command && item.folder.is_empty() {
                item.folder = self.folders.project.clone().unwrap_or_default();
            }
        }
        let desktop = self.desktop.clone();
        outcome.work = Some(Box::new(move || {
            for item in &others {
                if desktop.focus(item) {
                    continue;
                }
                if let Err(error) = desktop.open(item) {
                    if !is_workspace {
                        return Err(error);
                    }
                    failed.push(format!("{} ({error})", item.name));
                }
            }
            if failed.is_empty() {
                return Ok(());
            }
            let list = failed.join(", ");
            Err(CrafterError::app(format!("Did not open: {list}")))
        }));
        Ok(outcome)
    }

    fn open_folder(&mut self, path: &str) -> Result<Vec<Event>> {
        let path = self.folders.choose(path)?;
        Ok(vec![Event::ProjectChanged(fields(json!({
            "path": path,
            "recents": self.folders.recent,
        })))])
    }

    fn set_keys(&mut self, owner: &str, keys: &str, global: bool) -> Result<Vec<Event>> {
        let keys = match keys {
            "" => None,
            keys => Some(keys.parse::<Shortcut>()?),
        };
        if let Some(keys) = &keys {
            if let Some(problem) = keys.problem() {
                return Err(CrafterError::app(problem));
            }
            if let Some(name) = self.user_of(keys, owner) {
                return Err(CrafterError::app(format!("Already used by {name}.")));
            }
        }
        if let Ok(item) = self.item(owner).cloned() {
            let global = global && keys.is_some();
            let old = item.keys.parse().ok().filter(|_| item.global);
            self.move_hotkey(owner, old, keys.clone().filter(|_| global))?;
            let mut items = self.items.clone();
            let mut changed = item;
            changed.keys = keys.map(|k| k.to_string()).unwrap_or_default();
            changed.global = global;
            for item in items.iter_mut().filter(|item| item.id == owner) {
                item.clone_from(&changed);
            }
            self.store(items)?;
            return Ok(vec![Event::LaunchUpsert(self.launch_item(&changed))]);
        }
        let action = find(owner)?;
        if keys.is_none() {
            return Err(CrafterError::app(format!(
                "{} needs a shortcut.",
                action.name
            )));
        }
        self.set_action(action, keys)
    }

    fn set_action(
        &mut self,
        action: &'static Action,
        keys: Option<Shortcut>,
    ) -> Result<Vec<Event>> {
        if action.global {
            let new = keys.clone().or_else(|| default_keys(action));
            self.move_hotkey(action.id, self.keybinds.keys(action), new)?;
        }
        self.keybinds.set(action, keys)?;
        Ok(vec![Event::KeybindChanged(self.keybind(action))])
    }

    /// Asks Windows for the new keys. If another app has them, the old ones stay.
    fn move_hotkey(
        &mut self,
        owner: &str,
        old: Option<Shortcut>,
        new: Option<Shortcut>,
    ) -> Result<()> {
        let works = !self.refused.contains_key(owner);
        if old == new && works {
            return Ok(());
        }
        let moved = self.desktop.set_hotkey(owner, new.as_ref());
        if moved.is_ok() {
            self.refused.remove(owner);
        } else if works && old.is_some() {
            self.desktop.set_hotkey(owner, old.as_ref())?;
        }
        moved
    }

    fn reset(&mut self, action: Option<&str>) -> Result<Vec<Event>> {
        let actions: Vec<&'static Action> = match action {
            Some(id) => vec![find(id)?],
            None => ACTIONS.iter().collect(),
        };
        // A Launch item may have taken the default in the meantime. Actions among
        // themselves cannot clash when all of them are reset.
        for action in &actions {
            let Some(keys) = default_keys(action) else {
                continue;
            };
            let user = match actions.len() {
                1 => self.user_of(&keys, action.id),
                _ => self.item_with(&keys, action.id),
            };
            if let Some(user) = user {
                return Err(CrafterError::app(format!("{keys} is now used by {user}.")));
            }
        }
        let mut events = Vec::new();
        for action in actions {
            events.extend(self.set_action(action, None)?);
        }
        Ok(events)
    }

    /// Who has these keys, apart from `owner`.
    fn user_of(&self, keys: &Shortcut, owner: &str) -> Option<&str> {
        let action = ACTIONS
            .iter()
            .filter(|action| action.id != owner)
            .find(|action| self.keybinds.keys(action).as_ref() == Some(keys));
        match action {
            Some(action) => Some(action.name),
            None => self.item_with(keys, owner),
        }
    }

    fn item_with(&self, keys: &Shortcut, owner: &str) -> Option<&str> {
        let keys = keys.to_string();
        let mut items = self.items.iter();
        items
            .find(|item| item.id != owner && item.keys == keys)
            .map(|item| item.name.as_str())
    }

    fn global_keys(&self) -> Vec<(String, Shortcut)> {
        let actions = ACTIONS.iter().filter(|action| action.global);
        let actions = actions.filter_map(|a| Some((a.id.to_owned(), self.keybinds.keys(a)?)));
        let items = self.items.iter().filter(|item| item.global);
        let items = items.filter_map(|item| Some((item.id.clone(), item.keys.parse().ok()?)));
        actions.chain(items).collect()
    }

    fn keybind(&self, action: &Action) -> Fields {
        let keys = self.keybinds.keys(action);
        fields(json!({
            "action": action.id,
            "name": action.name,
            "keys": keys.as_ref().map(ToString::to_string),
            "global": action.global,
            "changed": keys != default_keys(action),
            "error": self.refused.get(action.id),
        }))
    }

    fn launch_item(&self, item: &LaunchItem) -> Fields {
        let mut fields = fields(json!(item));
        fields.insert("error".into(), json!(self.refused.get(&item.id)));
        fields
    }

    /// Saves the items, and keeps them if that worked. Comments beside items that stay are kept.
    fn store(&mut self, items: Vec<LaunchItem>) -> Result<()> {
        self.file.change(|document| {
            let old = document
                .get("item")
                .and_then(Item::as_array_of_tables)
                .cloned()
                .unwrap_or_default();
            let mut list = ArrayOfTables::new();
            for item in &items {
                let same = |table: &&Table| {
                    table.get("id").and_then(Item::as_str) == Some(item.id.as_str())
                };
                let mut table = old.iter().find(same).cloned().unwrap_or_default();
                write(item, &mut table);
                list.push(table);
            }
            document["item"] = Item::ArrayOfTables(list);
        })?;
        self.items = items;
        Ok(())
    }
}

/// Only what is not empty is written, so the file stays easy to read.
fn write(item: &LaunchItem, table: &mut Table) {
    let mut set = |name: &str, text: &str| {
        if text.is_empty() {
            table.remove(name);
        } else if table.get(name).and_then(Item::as_str) != Some(text) {
            table[name] = value(text);
        }
    };
    set("id", &item.id);
    set("kind", json!(item.kind).as_str().unwrap_or_default());
    set("name", &item.name);
    set("target", &item.target);
    set("folder", &item.folder);
    set("keys", &item.keys);
    for (name, on) in [("ask", item.ask), ("global", item.global)] {
        if on {
            table[name] = value(true);
        } else {
            table.remove(name);
        }
    }
    if item.items.is_empty() {
        table.remove("items");
    } else {
        let items: Array = item.items.iter().map(String::as_str).collect();
        table["items"] = value(items);
    }
}

fn check(item: &LaunchItem) -> Result<()> {
    let refuse = |why: &str| Err(CrafterError::app(why));
    let empty = match item.kind {
        LaunchKind::Workspace => item.items.is_empty(),
        _ => item.target.is_empty(),
    };
    if item.name.is_empty() || (empty && item.kind != LaunchKind::Workspace) {
        return refuse("Give it a name and a target.");
    }
    if empty && item.id.is_empty() {
        return refuse("Choose what the workspace opens.");
    }
    if item.name.chars().count() > MAX_NAME {
        return refuse("That name is too long.");
    }
    if [&item.name, &item.target, &item.folder]
        .iter()
        .any(|text| text.contains(char::is_control))
    {
        return refuse("Names and targets have one line.");
    }
    let is_website = ["https://", "http://"]
        .iter()
        .any(|start| item.target.len() > start.len() && item.target.starts_with(start));
    match item.kind {
        LaunchKind::Website if !is_website => refuse("An address starts with https:// or http://."),
        // Anything else could be a program or a command in disguise.
        LaunchKind::File | LaunchKind::Folder
            if !std::path::Path::new(&item.target).is_absolute() =>
        {
            refuse("Give the full path, such as D:\\Notes\\plan.txt.")
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Remembers what was asked. `Ctrl+Alt+T` belongs to another app.
    #[derive(Default)]
    struct Pretend {
        opened: Mutex<Vec<String>>,
        hotkeys: Mutex<BTreeMap<String, String>>,
    }

    impl Desktop for Pretend {
        fn focus(&self, item: &LaunchItem) -> bool {
            item.name == "Already open"
        }

        fn open(&self, item: &LaunchItem) -> Result<()> {
            if item.name == "Broken" {
                return Err(CrafterError::app("not found"));
            }
            self.opened.lock().unwrap().push(item.name.clone());
            Ok(())
        }

        fn reveal(&self, _path: &str) -> Result<()> {
            Ok(())
        }

        fn set_hotkey(&self, owner: &str, keys: Option<&Shortcut>) -> Result<()> {
            let mut hotkeys = self.hotkeys.lock().unwrap();
            hotkeys.remove(owner);
            let Some(keys) = keys.map(ToString::to_string) else {
                return Ok(());
            };
            if keys == "Ctrl+Alt+T" {
                return Err(CrafterError::app("Another app uses Ctrl+Alt+T."));
            }
            hotkeys.insert(owner.into(), keys);
            Ok(())
        }
    }

    struct Setup {
        folder: tempfile::TempDir,
        desktop: Arc<Pretend>,
        pad: Launchpad,
    }

    fn setup() -> Setup {
        let folder = tempfile::tempdir().unwrap();
        let desktop = Arc::new(Pretend::default());
        let (pad, problems) = Launchpad::open(&Paths::under(folder.path()), desktop.clone());
        assert!(problems.is_empty());
        Setup {
            folder,
            desktop,
            pad,
        }
    }

    impl Setup {
        fn again(&self) -> (Launchpad, Vec<CrafterError>) {
            Launchpad::open(&Paths::under(self.folder.path()), self.desktop.clone())
        }

        fn add(&mut self, kind: LaunchKind, name: &str, target: &str, items: &[&str]) -> String {
            let saved = self
                .pad
                .handle(LaunchCommand::Save(item(kind, name, target, items)));
            match &saved.unwrap().events[..] {
                [Event::LaunchUpsert(fields)] => fields["id"].as_str().unwrap().to_owned(),
                other => panic!("{other:?}"),
            }
        }

        fn keys(&mut self, owner: &str, keys: &str, global: bool) -> Result<Outcome> {
            self.pad.handle(LaunchCommand::SetKeys {
                owner: owner.into(),
                keys: keys.into(),
                global,
            })
        }
    }

    fn item(kind: LaunchKind, name: &str, target: &str, items: &[&str]) -> LaunchItem {
        LaunchItem {
            id: String::new(),
            kind,
            name: name.into(),
            target: target.into(),
            folder: String::new(),
            ask: false,
            items: items.iter().map(|id| (*id).to_owned()).collect(),
            keys: String::new(),
            global: false,
        }
    }

    fn refusal(result: Result<Outcome>) -> String {
        result.err().expect("should be refused").to_string()
    }

    #[test]
    fn items_survive_a_restart_with_the_users_comments() {
        let mut setup = setup();
        let id = setup.add(LaunchKind::Website, "Docs", "docs.rs", &[]);
        setup.keys(&id, "Ctrl+Alt+D", true).unwrap();
        let path = Paths::under(setup.folder.path()).launch();
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, text.replace("[[item]]", "# mine\n[[item]]")).unwrap();

        let (mut pad, problems) = setup.again();
        assert!(problems.is_empty());
        let docs = pad.item(&id).unwrap().clone();
        assert_eq!(docs.target, "https://docs.rs");
        assert_eq!((docs.keys.as_str(), docs.global), ("Ctrl+Alt+D", true));
        let renamed = LaunchItem {
            name: "Rust docs".into(),
            keys: String::new(),
            ..docs
        };
        pad.handle(LaunchCommand::Save(renamed)).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("# mine") && text.contains("Rust docs"),
            "{text}"
        );
        assert!(
            text.contains("Ctrl+Alt+D"),
            "editing keeps the shortcut: {text}"
        );
    }

    #[test]
    fn a_file_with_a_mistake_is_reported_and_never_overwritten() {
        let setup = setup();
        let path = Paths::under(setup.folder.path()).launch();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        for bad in [
            "[[item",
            "[[item]]\nkind = \"app\"",
            "[[item]]\nkind = \"spaceship\"\nname = \"x\"",
            "[[item]]\nid = \"1\"\nkind = \"website\"\nname = \"x\"\ntarget = \"javascript:1\"",
        ] {
            std::fs::write(&path, bad).unwrap();
            let (mut pad, problems) = setup.again();
            assert!(problems[0].to_string().contains("launch.toml"), "{bad}");
            let new = item(LaunchKind::Website, "a", "https://a", &[]);
            refusal(pad.handle(LaunchCommand::Save(new)));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), bad);
        }
    }

    #[test]
    fn a_workspace_opens_everything_and_names_what_failed() {
        let mut setup = setup();
        let folder = setup.folder.path().join("my project");
        std::fs::create_dir(&folder).unwrap();
        let folder = folder.to_str().unwrap().to_owned();
        let ids = [
            setup.add(LaunchKind::App, "Editor", r"C:\editor.exe", &[]),
            setup.add(LaunchKind::App, "Broken", r"C:\broken.exe", &[]),
            setup.add(LaunchKind::App, "Already open", r"C:\open.exe", &[]),
            setup.add(LaunchKind::Folder, "Project", &folder, &[]),
            setup.add(LaunchKind::Website, "Docs", "https://docs.rs", &[]),
        ];
        let ids: Vec<_> = ids.iter().map(String::as_str).collect();
        let all = setup.add(LaunchKind::Workspace, "Everything", "", &ids);
        let outcome = setup.pad.handle(LaunchCommand::Run(all.clone())).unwrap();
        assert!(matches!(&outcome.events[..], [Event::ProjectChanged(p)]
            if p["path"] == folder.as_str()));
        let error = outcome.work.unwrap()().unwrap_err().to_string();
        assert_eq!(error, "Did not open: Broken (not found)");
        assert_eq!(*setup.desktop.opened.lock().unwrap(), ["Editor", "Docs"]);

        // What is removed leaves the workspace too.
        setup
            .pad
            .handle(LaunchCommand::Remove(ids[1].into()))
            .unwrap();
        assert_eq!(setup.pad.item(&all).unwrap().items.len(), 4);
        let (pad, _) = setup.again();
        assert_eq!(pad.folders.recent, [folder]);
        let nested = item(LaunchKind::Workspace, "Nested", "", &[&all]);
        refusal(setup.pad.handle(LaunchCommand::Save(nested)));
    }

    #[test]
    fn a_clash_is_refused_and_named() {
        let mut setup = setup();
        let id = setup.add(LaunchKind::Website, "Docs", "https://docs.rs", &[]);
        assert_eq!(
            refusal(setup.keys("launch", "Ctrl+K", false)),
            "Already used by Command search."
        );
        setup.keys(&id, "Ctrl+J", false).unwrap();
        assert_eq!(
            refusal(setup.keys("launch", "Ctrl+J", false)),
            "Already used by Docs."
        );
        refusal(setup.keys("launch", "K", false));
        refusal(setup.keys("launch", "", false));
        // The same keys again are no clash with itself.
        setup.keys("launch", "Ctrl+Shift+L", false).unwrap();

        setup.keys("search", "Ctrl+P", false).unwrap();
        setup.keys(&id, "Ctrl+K", false).unwrap();
        let reset = LaunchCommand::ResetKeys(Some("search".into()));
        assert_eq!(
            refusal(setup.pad.handle(reset)),
            "Ctrl+K is now used by Docs."
        );
        setup.keys(&id, "", false).unwrap();
        setup.pad.handle(LaunchCommand::ResetKeys(None)).unwrap();
        let (pad, _) = setup.again();
        assert_eq!(pad.state()["keybinds"][0]["keys"], "Ctrl+K");
        assert_eq!(pad.state()["keybinds"][0]["changed"], false);
    }

    #[test]
    fn keys_of_another_app_are_refused_and_the_old_ones_stay() {
        let mut setup = setup();
        let hotkeys = |setup: &Setup| setup.desktop.hotkeys.lock().unwrap().clone();
        assert_eq!(hotkeys(&setup)["quick-bar"], "Ctrl+Alt+Space");
        refusal(setup.keys("quick-bar", "Ctrl+Alt+T", true));
        assert_eq!(hotkeys(&setup)["quick-bar"], "Ctrl+Alt+Space");
        setup.keys("quick-bar", "Ctrl+Alt+Q", true).unwrap();
        assert_eq!(hotkeys(&setup)["quick-bar"], "Ctrl+Alt+Q");

        let id = setup.add(LaunchKind::Website, "Docs", "https://docs.rs", &[]);
        setup.keys(&id, "Ctrl+Alt+D", true).unwrap();
        assert_eq!(hotkeys(&setup)[&id], "Ctrl+Alt+D");
        // Inside Crafter only.
        setup.keys(&id, "Ctrl+Alt+D", false).unwrap();
        assert!(!hotkeys(&setup).contains_key(&id));
        setup.keys(&id, "Ctrl+Alt+D", true).unwrap();
        setup.pad.handle(LaunchCommand::Remove(id.clone())).unwrap();
        assert!(!hotkeys(&setup).contains_key(&id));

        let path = Paths::under(setup.folder.path()).keybinds();
        std::fs::write(&path, "[keys]\nquick-bar = \"Ctrl+Alt+T\"").unwrap();
        let (mut pad, problems) = setup.again();
        assert!(problems.is_empty());
        let quick = |pad: &Launchpad| pad.keybind(find("quick-bar").unwrap());
        assert_eq!(quick(&pad)["error"], "Another app uses Ctrl+Alt+T.");
        pad.handle(LaunchCommand::ResetKeys(Some("quick-bar".into())))
            .unwrap();
        assert_eq!(quick(&pad)["error"], serde_json::Value::Null);
    }

    #[test]
    fn defaults_do_not_clash() {
        let keys: std::collections::HashSet<_> = ACTIONS.iter().map(default_keys).collect();
        assert_eq!(keys.len(), ACTIONS.len());
        assert!(!keys.contains(&None));
    }
}
