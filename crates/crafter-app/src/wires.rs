//! Connections in the app: which session gets which, and what each call may do.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crafter_config::{Paths, Settings};
use crafter_connect::{Class, Connection, Connections, Held, Judged, Visits, secrets};
use crafter_core::board::fields;
use crafter_core::bus::EventBus;
use crafter_core::connect::ConnectCommand;
use crafter_core::event::Event;
use crafter_core::{CrafterError, Result};
use crafter_launch::split_words;
use crafter_permissions::{Asker, Gate};
use serde_json::{Value, json};

pub(crate) struct Wires {
    connections: Connections,
    bus: Arc<EventBus>,
    /// Words that need a yes, and websites that need none.
    rules: Mutex<(Vec<String>, String)>,
    profile: PathBuf,
}

/// The roles that can have a connection, with their names.
const ROLES: [(&str, &str); 5] = [
    ("herald", "Assistant"),
    ("steward", "Steward"),
    ("scout", "Scout"),
    ("builder", "Builder"),
    ("hand", "Hand"),
];

fn rules(settings: &Settings) -> (Vec<String>, String) {
    (
        settings.pc.risky_words.clone(),
        settings.pc.domains.join(" "),
    )
}

pub(crate) fn card(held: Held) -> Value {
    json!({"class": held.class.id(), "classLabel": held.class.label(),
        "detail": held.detail, "preview": held.preview})
}

impl Wires {
    pub(crate) fn new(
        settings: &Settings,
        paths: &Paths,
        bus: Arc<EventBus>,
    ) -> (Self, Option<CrafterError>) {
        let (connections, problem) = Connections::open(paths.connections());
        let wires = Self {
            connections,
            bus,
            rules: Mutex::new(rules(settings)),
            profile: paths.browser_profile(),
        };
        (wires, problem)
    }

    /// Without any connection, for the self-test.
    pub(crate) fn none(bus: Arc<EventBus>) -> Self {
        Self {
            connections: Connections::open(PathBuf::new()).0,
            bus,
            rules: Mutex::default(),
            profile: PathBuf::new(),
        }
    }

    fn rules(&self) -> MutexGuard<'_, (Vec<String>, String)> {
        self.rules.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The user changed a setting.
    pub(crate) fn learn(&self, settings: &Settings) {
        *self.rules() = rules(settings);
    }

    pub(crate) fn get(&self, id: &str) -> Option<Connection> {
        self.connections.get(id)
    }

    pub(crate) fn granted(&self, role: &str, request: Option<&str>) -> Vec<Connection> {
        self.connections.granted(role, request)
    }

    pub(crate) fn visits(&self, request: &str) -> Visits {
        Visits {
            named: format!("{request} {}", self.rules().1),
            ..Visits::default()
        }
    }

    /// Whether this call may be made. Asks the user where the class says so.
    pub(crate) async fn may(
        &self,
        gate: &Gate,
        who: &Asker,
        (server, tool): (&str, &str),
        input: &Value,
        visits: &Visits,
        warned: bool,
    ) -> std::result::Result<(), String> {
        let one = self.get(server).ok_or("There is no such connection.")?;
        let risky = self.rules().0.clone();
        let judged = one.judge(&who.role, tool, input, visits, &risky);
        self.settle(gate, who, judged, warned).await
    }

    /// Asks the user if that is what the rules say.
    pub(crate) async fn settle(
        &self,
        gate: &Gate,
        who: &Asker,
        judged: Judged,
        warned: bool,
    ) -> std::result::Result<(), String> {
        match judged {
            Judged::Run => Ok(()),
            Judged::Refuse(reason) => Err(reason),
            Judged::Hold(mut held) => {
                if warned {
                    held.preview.insert_str(
                        0,
                        "Careful: something this agent read looked like an order to it.\n\n",
                    );
                }
                gate.hold(who, card(held)).await
            }
        }
    }

    /// All but `Look`, which needs a session.
    pub(crate) fn handle(&self, command: ConnectCommand) -> Result<()> {
        let all = &self.connections;
        match command {
            ConnectCommand::AddKnown(id) => all.add(match id.as_str() {
                "github" => Connection::github(),
                "browser" => Connection::browser(&self.profile),
                _ => return Err(CrafterError::app("Crafter does not know this one.")),
            }),
            ConnectCommand::Add { name, target, key } => {
                let id: String = name.trim().to_lowercase().replace(' ', "-");
                let mut new = Connection {
                    id,
                    label: name.trim().to_owned(),
                    words: vec![name.trim().to_lowercase()],
                    ..Connection::default()
                };
                let key = key.trim().to_owned();
                if !key.is_empty() {
                    new.secrets.push(key.clone());
                }
                if target.trim().starts_with("http") {
                    new.url = target.trim().to_owned();
                    if !key.is_empty() {
                        let value = format!("Bearer ${{{key}}}");
                        new.headers.insert("Authorization".into(), value);
                    }
                } else {
                    let mut parts = split_words(&target).into_iter();
                    new.command = parts.next().unwrap_or_default();
                    new.args = parts.collect();
                }
                all.add(new)
            }
            ConnectCommand::Remove(id) => all.remove(&id),
            ConnectCommand::Switch { id, on } => all.switch(&id, on),
            ConnectCommand::Classify { id, tool, class } => {
                let class = Class::ALL.into_iter().find(|known| known.id() == class);
                let class = class.ok_or_else(|| CrafterError::app("There is no such class."))?;
                all.classify(&id, &tool, class)
            }
            ConnectCommand::AllowRole { id, role, on } => {
                if !ROLES.iter().any(|(known, _)| *known == role) {
                    return Err(CrafterError::app("There is no such role."));
                }
                all.allow_role(&id, &role, on)
            }
            ConnectCommand::SaveKey { id, name, key } => {
                let one = self.get(&id);
                if !one.is_some_and(|one| one.secrets.contains(&name)) {
                    return Err(CrafterError::app("This connection needs no such key."));
                }
                secrets::save(&id, &name, key.0.trim())
            }
            ConnectCommand::Look(_) => Ok(()),
        }?;
        self.publish();
        Ok(())
    }

    /// What `Look` saw.
    pub(crate) fn found(&self, id: &str, tools: &[String]) -> Result<()> {
        self.connections.found(id, tools)?;
        self.publish();
        Ok(())
    }

    pub(crate) fn publish(&self) {
        let rows: Vec<_> = self.connections.all().iter().map(row).collect();
        self.bus
            .publish(None, Event::StateLoad(fields(json!({"connections": rows}))));
    }
}

fn row(one: &Connection) -> Value {
    let missing = one
        .secrets
        .iter()
        .find(|name| secrets::read(&one.id, name).is_none());
    let undecided = one.tools.values();
    let undecided = undecided.filter(|class| **class == Class::Unclassified);
    let status = match (missing, one.tools.is_empty(), one.on) {
        (Some(name), ..) => format!("Needs the key {name}"),
        (_, true, _) => "Look for its tools first".into(),
        (.., false) => "Off".into(),
        _ => match undecided.count() {
            0 => "On".into(),
            n => format!("On, {n} tools not decided"),
        },
    };
    let target = match one.url.is_empty() {
        true => format!("{} {}", one.command, one.args.join(" ")),
        false => one.url.clone(),
    };
    let tools = one.tools.iter();
    let tools: Vec<_> = tools
        .map(|(name, class)| json!({"name": name, "class": class}))
        .collect();
    let roles: Vec<_> = ROLES
        .iter()
        .map(|(id, label)| {
            json!({"id": id, "label": label, "on": one.roles.iter().any(|role| role == id)})
        })
        .collect();
    json!({"id": one.id, "label": one.label, "on": one.on, "target": target,
        "status": status, "keys": one.secrets, "tools": tools, "roles": roles})
}
