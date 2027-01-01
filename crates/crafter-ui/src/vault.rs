//! The Vault page: folders, search and one open note.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use crafter_core::facade::Command;
use crafter_core::launch::LaunchCommand;
use crafter_core::vault::{Answer, Entry, NoteView, Owner, Query, VaultCommand, VaultStatus};
use slint::{SharedString, StyledText};

use crate::markdown::{self, Kind, Link};
use crate::shell::Shell;
use crate::slint_ui::{NoteBlock, NoteShown, Tone, Ui, VaultHit, VaultRow, VaultSetup};
use crate::view::model;

/// What the page shows. The notes themselves stay in the core.
#[derive(Default)]
pub struct VaultPage {
    status: RefCell<VaultStatus>,
    open: RefCell<BTreeSet<String>>,
    folders: RefCell<HashMap<String, Vec<Entry>>>,
    links: RefCell<Vec<Link>>,
    /// Counts the searches, so that a slow answer does not replace a newer one.
    search: Cell<u32>,
}

impl Shell {
    pub(crate) fn connect_vault(self: &Rc<Self>, ui: &Ui) {
        on!(self, ui.on_toggle_folder, |shell, path| shell
            .toggle_folder(&path));
        on!(self, ui.on_open_note, |shell, path| shell.open_note(&path));
        on!(self, ui.on_follow_link, |shell, number| shell
            .follow_link(&number));
        on!(self, ui.on_follow_answer, |shell, message, number| shell
            .follow_answer(&message, &number));
        on!(self, ui.on_search_notes, |shell, text| shell
            .search_notes(&text));
        on!(self, ui.on_check_vault, |shell| shell.check_vault());
        on!(self, ui.on_browse_vault, |shell| {
            shell.pick_path(true, "Choose your Obsidian vault", |shell, path| {
                shell.ui().set_vault_path(path.into());
                shell.check_vault();
            });
        });
        on!(self, ui.on_connect_vault, |shell| shell.connect_checked());
        on!(self, ui.on_change_vault, |shell| {
            let ui = shell.ui();
            ui.set_vault_path(ui.get_vault_folder());
            ui.set_vault_setup(VaultSetup::default());
            ui.set_vault_connected(false);
            shell.go("vault");
        });
        on!(self, ui.on_rebuild_index, |shell| {
            shell.send(Command::Vault(VaultCommand::RebuildIndex));
        });
    }

    pub(crate) fn ask(
        self: &Rc<Self>,
        query: Query,
        then: impl FnOnce(&Rc<Self>, Answer) + 'static,
    ) {
        self.ask_or(query, then, |shell, error| shell.toast(&error, Tone::Red));
    }

    pub(crate) fn ask_or(
        self: &Rc<Self>,
        query: Query,
        then: impl FnOnce(&Rc<Self>, Answer) + 'static,
        failed: impl FnOnce(&Rc<Self>, String) + 'static,
    ) {
        let answer = self.facade.ask(query);
        let weak = Rc::downgrade(self);
        self.spawn(async move {
            let Ok(answer) = answer.await else { return };
            let Some(shell) = weak.upgrade() else { return };
            match answer {
                Ok(answer) => then(&shell, answer),
                Err(error) => failed(&shell, error.to_string()),
            }
        });
    }

    /// After the vault or something in it has changed.
    pub(crate) fn show_vault(self: &Rc<Self>) {
        let status = self.store.borrow().vault.clone();
        let ui = self.ui();
        let connected = !status.path.is_empty() && status.problem.is_none();
        let page = &self.vault;
        if status.path != page.status.borrow().path || !connected {
            page.folders.borrow_mut().clear();
            *page.open.borrow_mut() = BTreeSet::from([status.subtree.clone()]);
            ui.set_note(NoteShown::default());
            ui.set_vault_connected(connected);
        }
        ui.set_vault_folder(status.path.as_str().into());
        ui.set_vault_subtree(status.subtree.as_str().into());
        ui.set_vault_notes(status.notes as i32);
        ui.set_vault_indexing(status.indexing);
        ui.set_vault_problem(status.problem.clone().unwrap_or_default().into());
        if ui.get_vault_path().is_empty() {
            ui.set_vault_path(status.path.as_str().into());
        }
        *page.status.borrow_mut() = status;
        if connected && ui.get_page() == "vault" {
            let open: Vec<_> = page.open.borrow().iter().cloned().collect();
            for folder in open {
                self.load_folder(folder);
            }
        }
    }

    fn load_folder(self: &Rc<Self>, path: String) {
        self.ask(Query::Folder(path.clone()), |shell, answer| {
            if let Answer::Folder(entries) = answer {
                shell.vault.folders.borrow_mut().insert(path, entries);
                shell.show_tree();
            }
        });
    }

    fn toggle_folder(self: &Rc<Self>, path: &str) {
        let closed = self.vault.open.borrow_mut().remove(path);
        if closed {
            return self.show_tree();
        }
        self.vault.open.borrow_mut().insert(path.to_owned());
        self.load_folder(path.to_owned());
    }

    fn show_tree(&self) {
        let page = &self.vault;
        let status = page.status.borrow();
        let root = Entry {
            path: status.subtree.clone(),
            name: status.subtree.clone(),
            kind: String::new(),
            notes: status.notes,
        };
        let mut rows = Vec::new();
        add_rows(
            &mut rows,
            &root,
            0,
            &page.open.borrow(),
            &page.folders.borrow(),
        );
        self.ui().set_vault_rows(model(rows));
    }

    fn search_notes(self: &Rc<Self>, text: &str) {
        let page = &self.vault;
        let number = page.search.get().wrapping_add(1);
        page.search.set(number);
        if text.trim().is_empty() {
            self.ui().set_vault_searching(false);
            return;
        }
        self.ask(Query::Search(text.to_owned()), move |shell, answer| {
            let Answer::Search { hits, took } = answer else {
                return;
            };
            if shell.vault.search.get() != number {
                return;
            }
            let ui = shell.ui();
            let count = match hits.len() {
                0 => "No matches".into(),
                1 => "1 match".into(),
                50 => "The best 50 matches".into(),
                n => format!("{n} matches"),
            };
            let time = took.as_secs_f64() * 1000.0;
            ui.set_vault_timing(slint::format!("{count} in {time:.1} ms"));
            ui.set_vault_hits(model(hits.into_iter().map(|hit| VaultHit {
                path: hit.path.into(),
                title: hit.title.into(),
                summary: hit.summary.into(),
                kind: hit.kind.into(),
            })));
            ui.set_vault_searching(true);
        });
    }

    /// By its path, or by what a link calls it.
    pub(crate) fn open_note(self: &Rc<Self>, name: &str) {
        self.ask(Query::Note(name.to_owned()), |shell, answer| {
            if let Answer::Note(note) = answer {
                shell.show_note(*note);
            }
        });
    }

    fn show_note(self: &Rc<Self>, note: NoteView) {
        let mut folder = note.path.as_str();
        let mut above = Vec::new();
        while let Some((parent, _)) = folder.rsplit_once('/') {
            above.push(parent.to_owned());
            folder = parent;
        }
        for path in above {
            if self.vault.open.borrow_mut().insert(path.clone()) {
                self.load_folder(path);
            }
        }
        let (mut blocks, links) = markdown::blocks(&note.body);
        // The title is above the note already.
        if blocks
            .first()
            .is_some_and(|b| b.kind == Kind::Heading(1) && b.texts[0].plain == note.title)
        {
            blocks.remove(0);
        }
        *self.vault.links.borrow_mut() = links;
        let ui = self.ui();
        let texts =
            |texts: &[String]| model(texts.iter().map(SharedString::from).collect::<Vec<_>>());
        let mut chips: Vec<String> = note.path.split('/').map(str::to_owned).collect();
        chips.pop();
        ui.set_note_blocks(model(blocks.iter().map(shown).collect::<Vec<_>>()));
        ui.set_note(NoteShown {
            chips: texts(&chips),
            tags: texts(&note.tags),
            path: note.path.into(),
            title: note.title.into(),
            kind: note.kind.into(),
            status: note.status.into(),
            summary: note.summary.into(),
            proposal: note.proposal.unwrap_or_default().into(),
        });
        self.show_tree();
        if ui.get_page() != "vault" {
            self.go("vault");
        }
    }

    fn follow_link(self: &Rc<Self>, number: &str) {
        let links = self.vault.links.borrow();
        let link = number
            .parse()
            .ok()
            .and_then(|n: usize| links.get(n))
            .cloned();
        drop(links);
        self.open_link(link);
    }

    /// A link in an answer of the chat.
    fn follow_answer(self: &Rc<Self>, message: &str, number: &str) {
        let store = self.store.borrow();
        let links = store
            .message(message)
            .map(|m| markdown::blocks(m.text("text")).1);
        let link = number
            .parse()
            .ok()
            .and_then(|n: usize| links?.into_iter().nth(n));
        drop(store);
        if let Some(Link::Note(_)) = link {
            self.go("vault");
        }
        self.open_link(link);
    }

    fn open_link(self: &Rc<Self>, link: Option<Link>) {
        match link {
            Some(Link::Note(name)) => self.open_note(&name),
            Some(Link::Web(url)) => self.send(Command::Launch(LaunchCommand::OpenWebsite(url))),
            None => {}
        }
    }

    fn check_vault(self: &Rc<Self>) {
        let path = self.ui().get_vault_path().trim().to_owned();
        self.ui().set_vault_setup(VaultSetup::default());
        self.ask_or(
            Query::Plan(path.into()),
            |shell, answer| {
                let Answer::Plan(plan) = answer else { return };
                let creates = plan.creates.iter().map(SharedString::from);
                shell.ui().set_vault_setup(VaultSetup {
                    checked: true,
                    error: "".into(),
                    folder: plan.folder.display().to_string().into(),
                    taken: plan.owner == Owner::SomeoneElse,
                    known: plan.owner == Owner::Crafter,
                    obsidian: plan.obsidian,
                    creates: model(creates.collect::<Vec<_>>()),
                });
            },
            |shell, error| {
                shell.ui().set_vault_setup(VaultSetup {
                    error: error.into(),
                    ..VaultSetup::default()
                });
            },
        );
    }

    fn connect_checked(self: &Rc<Self>) {
        let ui = self.ui();
        let command = VaultCommand::Connect {
            path: ui.get_vault_path().trim().to_owned(),
            // The page has said that the folder exists already.
            adopt: ui.get_vault_setup().taken,
        };
        self.send_then(Command::Vault(command), |shell, done| {
            if done.is_ok() {
                let ui = shell.ui();
                ui.set_vault_setup(VaultSetup::default());
                ui.set_vault_connected(true);
                shell.toast("Your vault is connected", Tone::Green);
            }
        });
    }
}

fn add_rows(
    rows: &mut Vec<VaultRow>,
    entry: &Entry,
    depth: i32,
    open: &BTreeSet<String>,
    folders: &HashMap<String, Vec<Entry>>,
) {
    let folder = entry.kind.is_empty() && !entry.name.ends_with(".md");
    let is_open = folder && open.contains(&entry.path);
    rows.push(VaultRow {
        path: entry.path.as_str().into(),
        name: entry.name.as_str().into(),
        kind: entry.kind.as_str().into(),
        depth,
        folder,
        open: is_open,
        notes: entry.notes as i32,
    });
    if is_open {
        for entry in folders.get(&entry.path).into_iter().flatten() {
            add_rows(rows, entry, depth + 1, open, folders);
        }
    }
}

pub(crate) fn shown(block: &markdown::Block) -> NoteBlock {
    let first = &block.texts[0];
    let (kind, level) = match block.kind {
        Kind::Heading(level) => ("heading", i32::from(level)),
        Kind::Text => ("text", 0),
        Kind::Code => ("code", 0),
        Kind::Rule => ("rule", 0),
        Kind::Row(head) => ("row", i32::from(head)),
    };
    let cells = match block.kind {
        Kind::Row(_) => block.texts.iter().map(markdown::Text::styled).collect(),
        _ => Vec::new(),
    };
    NoteBlock {
        kind: kind.into(),
        level,
        depth: block.depth.into(),
        quoted: block.quoted,
        mark: block.mark.as_str().into(),
        plain: first.plain(),
        text: match block.kind {
            Kind::Text => first.styled(),
            _ => StyledText::default(),
        },
        cells: model(cells),
    }
}
