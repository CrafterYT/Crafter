//! Settings that are plain rows, connections, and the page of other agents.

use std::rc::Rc;

use crafter_core::connect::{ConnectCommand, Secret};
use crafter_core::event::Fields;
use crafter_core::facade::Command;
use crafter_core::launch::LaunchCommand;
use crafter_core::others::OthersCommand;
use serde_json::Value;
use slint::{Model, ModelRc, VecModel};

use crate::shell::{Pending, Shell};
use crate::slint_ui::{OtherRow, OtherTalk, SheetRow, Tone, Ui};
use crate::store::{Store, text};
use crate::view::sync;

/// Between the parts of an id. No name has it.
const CUT: char = '\t';

fn flag(item: &Fields, name: &str) -> bool {
    item.get(name).and_then(Value::as_bool).unwrap_or_default()
}

fn list<'a>(item: &'a Fields, name: &str) -> impl Iterator<Item = &'a Value> {
    item.get(name)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

struct Page<'a> {
    page: &'a str,
    rows: Vec<SheetRow>,
}

impl Page<'_> {
    fn add(&mut self, kind: &str, id: &[&str], (name, note): (&str, &str), value: &str, on: bool) {
        self.rows.push(SheetRow {
            page: self.page.into(),
            kind: kind.into(),
            id: id.join(&CUT.to_string()).into(),
            name: name.into(),
            note: note.into(),
            value: value.into(),
            on,
        });
    }
}

fn connections(store: &Store) -> Vec<SheetRow> {
    let mut page = Page {
        page: "connections",
        rows: Vec::new(),
    };
    let known = |id: &str| store.connections.iter().any(|one| text(one, "id") == id);
    for one in &store.connections {
        let id = text(one, "id");
        let label = text(one, "label");
        page.add(
            "head",
            &["", id],
            (label, text(one, "target")),
            text(one, "status"),
            false,
        );
        page.add("switch", &["switch", id], ("On", ""), "", flag(one, "on"));
        for key in list(one, "keys").filter_map(Value::as_str) {
            let note =
                "Kept in Windows Credential Manager, never in a file. It is not shown again.";
            page.add("secret", &["key", id, key], (key, note), "", false);
        }
        let note = "Starts it once and lists what it can do. A new tool stays blocked until \
            Crafter or you know what it does.";
        page.add(
            "button",
            &["look", id],
            ("Tools", note),
            "Look for tools",
            false,
        );
        for tool in list(one, "tools") {
            let part = |name: &str| tool[name].as_str().unwrap_or_default();
            page.add(
                "class",
                &["class", id, part("name")],
                (part("name"), ""),
                part("class"),
                false,
            );
        }
        for role in list(one, "roles") {
            let part = |name: &str| role[name].as_str().unwrap_or_default();
            let name = format!("{} may use it", part("label"));
            let on = role["on"].as_bool().unwrap_or_default();
            page.add("switch", &["role", id, part("id")], (&name, ""), "", on);
        }
        let note = "Its key is deleted from this PC too.";
        page.add(
            "danger",
            &["remove", id],
            ("Remove this connection", note),
            "Remove",
            false,
        );
    }
    page.add("head", &[], ("Add a connection", ""), "", false);
    if !known("github") {
        let note = "Reads issues, pull requests and code. You make a key on github.com under \
            Settings, Developer settings, Fine-grained tokens, and give it only what you want read.";
        page.add(
            "button",
            &["known", "github"],
            ("GitHub", note),
            "Add",
            false,
        );
    }
    if !known("browser") {
        let note = "Microsoft Edge with a profile of its own, for the Hand. Needs Node.js. The \
            first use downloads Microsoft's Playwright server from npm.";
        page.add(
            "button",
            &["known", "browser"],
            ("Browser", note),
            "Add",
            false,
        );
    }
    page.rows
}

/// What a row asks the core for.
pub(crate) fn command(id: &str, value: &str) -> Command {
    let mut parts = id.split(CUT).map(str::to_owned);
    let mut next = || parts.next().unwrap_or_default();
    let (verb, id, name) = (next(), next(), next());
    let on = value == "true";
    Command::Connect(match verb.as_str() {
        "switch" => ConnectCommand::Switch { id, on },
        "key" => ConnectCommand::SaveKey {
            id,
            name,
            key: Secret(value.into()),
        },
        "look" => ConnectCommand::Look(id),
        "class" => ConnectCommand::Classify {
            id,
            tool: name,
            class: value.into(),
        },
        "role" => ConnectCommand::AllowRole { id, role: name, on },
        "remove" => ConnectCommand::Remove(id),
        "known" => ConnectCommand::AddKnown(id),
        _ => {
            return Command::Sheet {
                id: verb,
                value: value.into(),
            };
        }
    })
}

fn put<T: Clone + PartialEq + 'static, K: Eq + std::hash::Hash>(
    now: ModelRc<T>,
    set: impl FnOnce(ModelRc<T>),
    rows: Vec<T>,
    key: impl Fn(&T) -> K,
) {
    // In place, so that a text that is being typed stays.
    match now.as_any().downcast_ref::<VecModel<T>>() {
        Some(_) if now.row_count() > 0 => {
            if let Some(now) = now.as_any().downcast_ref::<VecModel<T>>() {
                sync(now, rows, key);
            }
        }
        _ => set(Rc::new(VecModel::from(rows)).into()),
    }
}

pub(crate) fn show(ui: &Ui, store: &Store) {
    let own = store.sheet.iter().map(|item| SheetRow {
        page: text(item, "page").into(),
        kind: text(item, "kind").into(),
        id: text(item, "id").into(),
        name: text(item, "name").into(),
        note: text(item, "note").into(),
        value: text(item, "value").into(),
        on: flag(item, "on"),
    });
    let mut claude = Page {
        page: "claude",
        rows: Vec::new(),
    };
    if !store.runtime.is_empty() {
        let signed = match flag(&store.runtime, "signedIn") {
            true => "Signed in",
            false => "Not signed in",
        };
        let note =
            "Sign in once in a terminal: start claude and type /login. Crafter never sees it.";
        claude.add("info", &["signed"], ("Sign-in", note), signed, false);
        let version = text(&store.runtime, "version");
        claude.add("info", &["version"], ("Version", ""), version, false);
        let lock = text(&store.runtime, "enforcement");
        let note = "What the self-test found when Crafter started.";
        claude.add("info", &["lock"], ("Locks", note), lock, false);
        for test in list(&store.runtime, "selftest") {
            let name = test["name"].as_str().unwrap_or_default();
            let passed = test["ok"].as_bool() == Some(true);
            let result = if passed { "Passed" } else { "Failed" };
            claude.add("info", &["test", name], (name, ""), result, false);
        }
    }
    let rows = own.chain(claude.rows).chain(connections(store));
    let rows: Vec<_> = rows.collect();
    put(
        ui.get_sheet(),
        |rows| ui.set_sheet(rows),
        rows,
        |row| row.id.clone(),
    );

    let others = store.others.iter().map(|item| {
        let status = text(item, "status");
        OtherRow {
            id: text(item, "id").into(),
            label: text(item, "label").into(),
            company: text(item, "company").into(),
            status: status.into(),
            tone: match status {
                "On" => Tone::Green,
                "Watching" => Tone::Yellow,
                _ => Tone::None,
            },
            install: text(item, "install").into(),
            terms: text(item, "terms").into(),
            program: text(item, "program").into(),
            on: flag(item, "on"),
            control: flag(item, "control"),
        }
    });
    put(
        ui.get_others(),
        |rows| ui.set_others(rows),
        others.collect(),
        |row| row.id.clone(),
    );

    let talks = store.other_talks.iter().map(|item| {
        let odd = flag(item, "odd");
        let tokens = item.get("tokens").and_then(Value::as_u64);
        let last = item.get("last").and_then(Value::as_str).unwrap_or_default();
        OtherTalk {
            id: text(item, "id").into(),
            agent: text(item, "agent").into(),
            label: text(item, "label").into(),
            project: text(item, "project").into(),
            task: match odd {
                true => "This version is not supported yet".into(),
                false => text(item, "task").into(),
            },
            state: match text(item, "state") {
                "working" => "Working",
                "ended" => "Ended",
                _ => "Unknown",
            }
            .into(),
            last: when(last).into(),
            tokens: tokens
                .map_or_else(|| "Not available".into(), crate::cards::thousands)
                .into(),
            ours: flag(item, "ours"),
            go_on: flag(item, "goOn"),
        }
    });
    let key = |row: &OtherTalk| (row.agent.clone(), row.id.clone());
    put(
        ui.get_other_talks(),
        |rows| ui.set_other_talks(rows),
        talks.collect(),
        key,
    );
}

fn when(at: &str) -> String {
    let at: Option<jiff::Timestamp> = at.parse().ok();
    at.map(|at| at.to_zoned_datetime(jiff::tz::TimeZone::system()))
        .map(|at| at.strftime("%-d %b, %H:%M").to_string())
        .unwrap_or_default()
}

impl Shell {
    pub(crate) fn do_row(self: &Rc<Self>, id: &str, value: &str) {
        let looks = id.starts_with("look");
        self.send_then(command(id, value), move |shell, done| {
            if done.is_ok() && looks {
                shell.say("These are its tools now.", Tone::Green);
            }
        });
    }

    pub(crate) fn connect_sheet(self: &Rc<Self>, ui: &Ui) {
        on!(self, ui.on_sheet_do, |shell, id, value| {
            let store = shell.store.borrow();
            let row = store
                .sheet
                .iter()
                .find(|row| text(row, "id") == id.as_str());
            let question = row.map_or("", |row| text(row, "confirm")).to_owned();
            drop(store);
            if question.is_empty() {
                shell.do_row(&id, &value);
            } else {
                shell.ask_user(Pending::Row(id.into(), value.into(), question));
            }
        });
        on!(self, ui.on_add_connection, |shell, name, target, key| {
            let (name, target, key) = (name.into(), target.into(), key.into());
            shell.send(Command::Connect(ConnectCommand::Add { name, target, key }));
        });
        on!(self, ui.on_set_up_other, |shell, id, control, command| {
            let (id, command) = (id.into(), command.into());
            let set_up = OthersCommand::SetUp {
                id,
                control,
                command,
            };
            shell.send_then(Command::Others(set_up), |shell, done| {
                if done.is_ok() {
                    shell.ui().set_other_step(3);
                }
            });
        });
        on!(self, ui.on_test_other, |shell, id| {
            let test = Command::Others(OthersCommand::Test(id.into()));
            shell.send_then(test, |shell, done| {
                if done.is_ok() {
                    shell.say("It starts. It is ready.", Tone::Green);
                }
            });
        });
        on!(self, ui.on_turn_off_other, |shell, id| shell
            .send(Command::Others(OthersCommand::TurnOff(id.into()))));
        on!(self, ui.on_go_on_other, |shell, agent, session, text| {
            let (agent, session, text) = (agent.into(), session.into(), text.into());
            let go_on = OthersCommand::GoOn {
                agent,
                session,
                text,
            };
            shell.send_then(Command::Others(go_on), |shell, done| {
                if done.is_ok() {
                    shell.go("chat");
                }
            });
        });
        on!(self, ui.on_open_page, |shell, address| shell.send(
            Command::Launch(LaunchCommand::OpenWebsite(address.into()))
        ));
        on!(self, ui.on_stop_hand, |shell| shell.send(Command::Launch(
            LaunchCommand::Pressed("stop-hand".into())
        )));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_becomes_its_command() {
        let is = |id: &str, value: &str, wanted| assert_eq!(command(id, value), wanted);
        let id = || "github".to_owned();
        is(
            "switch\tgithub",
            "true",
            Command::Connect(ConnectCommand::Switch { id: id(), on: true }),
        );
        let class = ConnectCommand::Classify {
            id: id(),
            tool: "a:b".into(),
            class: "read".into(),
        };
        is("class\tgithub\ta:b", "read", Command::Connect(class));
        let set = Command::Sheet {
            id: "set:pc.hand".into(),
            value: "true".into(),
        };
        is("set:pc.hand", "true", set);
    }
}
