//! The Launch page, shortcuts and the folder the user works in.

use std::rc::Rc;

use crafter_core::event::Fields;
use crafter_core::facade::Command;
use crafter_core::launch::{LaunchCommand, LaunchItem, LaunchKind};
use serde_json::Value;
use slint::winit_030::WinitWindowAccessor;
use slint::{ComponentHandle, Model};

use crate::cards::last_parts;
use crate::shell::{Pending, Shell};
use crate::slint_ui::{Keybind, LaunchGroup, LaunchTile, Pick, Tone, Ui};
use crate::store::{Store, text};
use crate::view::model;
use crate::windows::{desktop, keys};

/// Kind, title and a line about it.
const GROUPS: [(&str, &str, &str); 7] = [
    ("workspace", "Workspaces", "One click opens the whole set."),
    ("app", "Apps", ""),
    ("folder", "Folders", ""),
    ("file", "Files", ""),
    ("website", "Websites", ""),
    ("command", "Commands", ""),
    ("playbook", "Playbooks", ""),
];

pub fn icon(kind: &str) -> &'static str {
    match kind {
        "workspace" => "bolt",
        "folder" => "folder",
        "file" => "file",
        "website" => "link",
        "command" => "term",
        "playbook" => "book",
        _ => "hive",
    }
}

pub fn show(ui: &Ui, store: &Store) {
    let groups = GROUPS.iter().filter_map(|&(kind, title, note)| {
        let items = store
            .launch
            .iter()
            .filter(|item| text(item, "kind") == kind);
        let tiles: Vec<_> = items.map(|item| tile(item, store)).collect();
        (!tiles.is_empty()).then(|| LaunchGroup {
            kind: kind.into(),
            title: title.into(),
            note: note.into(),
            tiles: model(tiles),
        })
    });
    ui.set_launch(model(groups));
    ui.set_keybinds(model(store.keybinds.iter().map(|bind| Keybind {
        action: text(bind, "action").into(),
        name: text(bind, "name").into(),
        keys: text(bind, "keys").into(),
        global: is_on(bind, "global"),
        changed: is_on(bind, "changed"),
        error: text(bind, "error").into(),
    })));
    if let Some(search) = store.keybind("search") {
        ui.set_search_keys(text(search, "keys").replace('+', " ").into());
    }
    let project = store.project.as_deref().unwrap_or_default();
    ui.set_project(last_parts(project, 1).into());
    ui.set_project_path(project.into());
}

fn is_on(fields: &Fields, name: &str) -> bool {
    fields
        .get(name)
        .and_then(Value::as_bool)
        .unwrap_or_default()
}

fn tile(item: &Fields, store: &Store) -> LaunchTile {
    let kind = text(item, "kind");
    let target = if kind == "workspace" {
        let names = parts(item).filter_map(|id| store.launch_item(id));
        names
            .map(|item| text(item, "name"))
            .collect::<Vec<_>>()
            .join(" + ")
    } else {
        text(item, "target").to_owned()
    };
    LaunchTile {
        id: text(item, "id").into(),
        kind: kind.into(),
        icon: icon(kind).into(),
        name: text(item, "name").into(),
        target: target.into(),
        keys: text(item, "keys").into(),
        global: is_on(item, "global"),
        error: text(item, "error").into(),
    }
}

/// The ids of what a workspace opens.
fn parts(item: &Fields) -> impl Iterator<Item = &str> {
    let items = item.get("items").and_then(Value::as_array);
    items.into_iter().flatten().filter_map(Value::as_str)
}

impl Shell {
    pub(crate) fn connect_launch(self: &Rc<Self>, ui: &Ui) {
        let weak = Rc::downgrade(self);
        ui.on_keys_pressed(move |text, ctrl, alt, shift| {
            weak.upgrade()
                .is_some_and(|shell| shell.keys_pressed(&text, ctrl, alt, shift))
        });
        ui.on_fits(|text, wanted| text.to_lowercase().contains(&wanted.trim().to_lowercase()));
        on!(self, ui.on_record, |shell, owner| {
            let ui = shell.ui();
            // A second click on the same button stops it.
            let again = ui.get_recording() == owner;
            ui.set_recording(if again { "".into() } else { owner });
        });
        on!(self, ui.on_set_global, |shell, owner, global| {
            let keys = shell.keys_of(&owner);
            shell.launch(LaunchCommand::SetKeys {
                owner: owner.into(),
                keys,
                global,
            });
        });
        on!(self, ui.on_clear_keys, |shell, owner| shell.launch(
            LaunchCommand::SetKeys {
                owner: owner.into(),
                keys: String::new(),
                global: false,
            }
        ));
        on!(self, ui.on_reset_keys, |shell, action| shell.launch(
            LaunchCommand::ResetKeys((!action.is_empty()).then(|| action.into()))
        ));
        on!(self, ui.on_open_folder, |shell| shell.choose_folder());
        on!(self, ui.on_open_recent, |shell, path| shell
            .open_folder(path.into()));
        on!(self, ui.on_run_item, |shell, id| shell.run_item(&id));
        on!(self, ui.on_reveal_item, |shell, id| shell
            .launch(LaunchCommand::Reveal(id.into())));
        on!(self, ui.on_edit_item, |shell, id| shell
            .fill_form(&id, false));
        on!(self, ui.on_copy_item, |shell, id| shell
            .fill_form(&id, true));
        on!(self, ui.on_remove_item, |shell, id| {
            let ui = shell.ui();
            if ui.get_form_id() == id {
                ui.set_form_open(false);
            }
            shell.launch(LaunchCommand::Remove(id.into()));
        });
        on!(self, ui.on_toggle_pick, |shell, id| shell.toggle_pick(&id));
        on!(self, ui.on_browse, |shell| shell.browse());
        on!(self, ui.on_save_item, |shell| shell.save_form());
    }

    fn launch(self: &Rc<Self>, command: LaunchCommand) {
        self.send(Command::Launch(command));
    }

    fn keys_of(&self, owner: &str) -> String {
        let store = self.store.borrow();
        let item = store.launch_item(owner).or_else(|| store.keybind(owner));
        item.map_or("", |item| text(item, "keys")).to_owned()
    }

    /// True if the keys were a shortcut, or were recorded as one.
    fn keys_pressed(self: &Rc<Self>, typed: &str, ctrl: bool, alt: bool, shift: bool) -> bool {
        let ui = self.ui();
        // A question comes first.
        if ui.get_confirm_open() {
            return false;
        }
        if self.shell_takes(typed, ctrl, shift) {
            return false;
        }
        let owner = ui.get_recording();
        let Some(pressed) = keys::shortcut(typed, ctrl, alt, shift) else {
            return !owner.is_empty();
        };
        if !owner.is_empty() {
            if pressed.key == "Esc" && !ctrl && !alt {
                ui.set_recording("".into());
            } else {
                self.record(owner.into(), pressed.to_string());
            }
            return true;
        }
        let pressed = pressed.to_string();
        let store = self.store.borrow();
        let has_keys = |fields: &&Fields| text(fields, "keys") == pressed;
        let action = store.keybinds.iter().find(has_keys);
        let item = store.launch.iter().find(has_keys);
        let (action, item) = (
            action.map(|action| text(action, "action").to_owned()),
            item.map(|item| text(item, "id").to_owned()),
        );
        drop(store);
        match (action, item) {
            (Some(action), _) => self.act(&action),
            (None, Some(item)) => self.run_item(&item),
            (None, None) => return false,
        }
        true
    }

    fn record(self: &Rc<Self>, owner: String, keys: String) {
        let global = {
            let store = self.store.borrow();
            store
                .launch_item(&owner)
                .is_some_and(|item| is_on(item, "global"))
        };
        let command = LaunchCommand::SetKeys {
            owner: owner.clone(),
            keys: keys.clone(),
            global,
        };
        // After a refusal it keeps listening, so the user can try other keys at once.
        self.send_then(Command::Launch(command), move |shell, done| {
            if done.is_ok() && shell.ui().get_recording() == owner {
                shell.ui().set_recording("".into());
                shell.toast(&format!("Shortcut set to {keys}"), Tone::Green);
            }
        });
    }

    fn act(self: &Rc<Self>, action: &str) {
        let ui = self.ui();
        match action {
            "search" => ui.set_palette_open(true),
            "open-folder" => self.choose_folder(),
            "sidebar" => ui.invoke_toggle_sidebar(),
            "target" => {
                let hive = ui.get_target() == "herald";
                ui.invoke_set_target(if hive { "hive" } else { "herald" }.into());
            }
            "composer" => {
                if ui.get_page() != "home" {
                    self.go("chat");
                }
                ui.set_composer_asked(ui.get_composer_asked().wrapping_add(1));
            }
            "terminal" => self.switch_view(),
            "new-tab" => self.new_tab(),
            "waiting" => ui.invoke_open_waiting("".into()),
            "stop-all" => self.ask_user(Pending::StopAll),
            "quick-bar" => self.toggle_quick_bar(false),
            page => self.go(page),
        }
    }

    pub(crate) fn is_launch(&self, id: &str) -> bool {
        self.store.borrow().launch_item(id).is_some()
    }

    pub(crate) fn run_item(self: &Rc<Self>, id: &str) {
        let (kind, ask) = match self.store.borrow().launch_item(id) {
            Some(item) => (text(item, "kind").to_owned(), is_on(item, "ask")),
            None => return,
        };
        if kind == "playbook" {
            self.show_window();
            self.go("playbooks");
        } else if ask {
            self.show_window();
            self.ask_user(Pending::Run(id.to_owned()));
        } else {
            self.launch(LaunchCommand::Run(id.to_owned()));
        }
    }

    fn choose_folder(self: &Rc<Self>) {
        self.pick_path(true, "Open a folder", |shell, path| shell.open_folder(path));
    }

    pub(crate) fn pick_path(
        self: &Rc<Self>,
        folder: bool,
        title: &'static str,
        chosen: impl FnOnce(&Rc<Self>, String) + 'static,
    ) {
        let weak = Rc::downgrade(self);
        self.spawn(async move {
            let Some(shell) = weak.upgrade() else { return };
            let window = shell.window().window().winit_window().await.ok();
            if let Some(path) = desktop::pick(folder, title, window.as_deref()).await {
                chosen(&shell, path);
            }
        });
    }

    fn browse(self: &Rc<Self>) {
        let kind = self.ui().get_form_kind();
        let folder = matches!(kind.as_str(), "folder" | "command");
        self.pick_path(folder, "Choose", move |shell, path| {
            let ui = shell.ui();
            if ui.get_form_name().is_empty() && kind != "command" {
                let name = last_parts(&path, 1);
                let name = if folder { name } else { without_ending(name) };
                ui.set_form_name(name.into());
            }
            match kind.as_str() {
                "command" => ui.set_form_folder(path.into()),
                _ => ui.set_form_target(path.into()),
            }
        });
    }

    /// Opens the form with an item in it. An empty id starts a new one.
    fn fill_form(self: &Rc<Self>, id: &str, copy: bool) {
        let ui = self.ui();
        let store = self.store.borrow();
        let item = store.launch_item(id).cloned().unwrap_or_default();
        let field = |name| text(&item, name);
        ui.set_form_id(if copy { "" } else { id }.into());
        ui.set_form_kind(
            if item.is_empty() {
                "app"
            } else {
                field("kind")
            }
            .into(),
        );
        ui.set_form_name(if copy {
            slint::format!("{} (copy)", field("name"))
        } else {
            field("name").into()
        });
        ui.set_form_target(field("target").into());
        ui.set_form_folder(field("folder").into());
        ui.set_form_ask(is_on(&item, "ask"));
        let chosen: Vec<&str> = parts(&item).collect();
        let others = store
            .launch
            .iter()
            .filter(|other| !matches!(text(other, "kind"), "workspace" | "playbook"));
        ui.set_form_picks(model(others.map(|other| {
            let id = text(other, "id");
            let place = chosen.iter().position(|chosen| *chosen == id);
            Pick {
                id: id.into(),
                icon: icon(text(other, "kind")).into(),
                name: text(other, "name").into(),
                place: place.map_or(0, |place| place as i32 + 1),
            }
        })));
        ui.set_form_open(true);
    }

    fn toggle_pick(&self, id: &str) {
        let picks = self.ui().get_form_picks();
        let mut all: Vec<Pick> = picks.iter().collect();
        let Some(at) = all.iter().position(|pick| pick.id == id) else {
            return;
        };
        let old = all[at].place;
        if old == 0 {
            all[at].place = all.iter().map(|pick| pick.place).max().unwrap_or(0) + 1;
        } else {
            all[at].place = 0;
            for pick in all.iter_mut().filter(|pick| pick.place > old) {
                pick.place -= 1;
            }
        }
        for (index, pick) in all.into_iter().enumerate() {
            picks.set_row_data(index, pick);
        }
    }

    fn save_form(self: &Rc<Self>) {
        let ui = self.ui();
        let kind = ui.get_form_kind();
        let Ok(kind) = serde_json::from_value::<LaunchKind>(kind.as_str().into()) else {
            return;
        };
        let is_command = kind == LaunchKind::Command;
        let mut picks: Vec<Pick> = ui.get_form_picks().iter().collect();
        picks.retain(|pick| pick.place > 0 && kind == LaunchKind::Workspace);
        picks.sort_by_key(|pick| pick.place);
        let item = LaunchItem {
            id: ui.get_form_id().into(),
            kind,
            name: ui.get_form_name().into(),
            target: if kind == LaunchKind::Workspace {
                String::new()
            } else {
                ui.get_form_target().into()
            },
            folder: if is_command {
                ui.get_form_folder().into()
            } else {
                String::new()
            },
            ask: is_command && ui.get_form_ask(),
            items: picks.into_iter().map(|pick| pick.id.into()).collect(),
            keys: String::new(),
            global: false,
        };
        let is_new = item.id.is_empty();
        self.send_then(
            Command::Launch(LaunchCommand::Save(item)),
            move |shell, done| {
                if done.is_ok() {
                    shell.ui().set_form_open(false);
                    let text = if is_new { "Added to Launch" } else { "Saved" };
                    shell.toast(text, Tone::Green);
                }
            },
        );
    }
}

/// `Code.exe` → `Code`.
fn without_ending(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((start, _)) if !start.is_empty() => start,
        _ => name,
    }
}
