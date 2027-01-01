//! The Zones page: the folders of this PC, the zone of each, and what was allowed beyond.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::rc::Rc;

use crafter_core::event::Zone;
use crafter_core::facade::Command;
use crafter_core::vault::{Answer, Query};
use crafter_core::zones::{Lasts, Until, ZonedPath, Zones, ZonesCommand};
use jiff::tz::TimeZone;
use slint::Model;

use crate::shell::{Pending, Shell};
use crate::slint_ui::{Segment, Tone, Ui, ZoneItem, ZonePolicy, ZoneRow, ZoneSeen};
use crate::view::model;

#[derive(Default)]
pub struct ZonesPage {
    open: RefCell<BTreeSet<String>>,
    /// Folders by the folder they are in. The drives are under "".
    folders: RefCell<HashMap<String, Vec<ZonedPath>>>,
    /// The way to the folders with rules is opened once.
    shown: Cell<bool>,
}

impl Shell {
    pub(crate) fn connect_zones(self: &Rc<Self>, ui: &Ui) {
        let lasts = Lasts::ALL.map(|lasts| Segment {
            id: lasts_id(lasts).into(),
            label: lasts.label().into(),
            ..Default::default()
        });
        ui.set_zone_lasts(model(lasts));
        on!(self, ui.on_toggle_zone_folder, |shell, path| {
            shell.toggle_zones(&path);
        });
        on!(self, ui.on_see_zone, |shell, path| shell.see_zone(&path));
        on!(self, ui.on_set_zone, |shell, path, zone| {
            shell.ask_zone(path.into(), zone_of(&zone));
        });
        on!(self, ui.on_remove_zone, |shell, path| {
            shell.send_zones(
                ZonesCommand::RemoveRule(path.into()),
                "Rule removed. It follows its parent again.",
            );
        });
        on!(self, ui.on_set_zone_policy, |shell, name, on| {
            let mut policy = shell.store.borrow().zones.policy;
            match name.as_str() {
                "trash" => policy.soft_delete = on,
                "yellow-reads" => policy.yellow_reads_free = on,
                _ => policy.red_grants_read_only = on,
            }
            shell.send(Command::Zones(ZonesCommand::SetPolicy(policy)));
        });
        on!(self, ui.on_set_grant_lasts, |shell, id| {
            let mut policy = shell.store.borrow().zones.policy;
            let chosen = Lasts::ALL.into_iter().find(|l| lasts_id(*l) == id.as_str());
            policy.red_grant_lasts = chosen.unwrap_or_default();
            shell.send(Command::Zones(ZonesCommand::SetPolicy(policy)));
        });
        on!(self, ui.on_revoke_grant, |shell, id| {
            let command = ZonesCommand::Revoke(id.into());
            shell.send_zones(command, "Taken back. It is locked again.");
        });
        on!(self, ui.on_forget_decision, |shell, id| {
            let command = ZonesCommand::Forget(id.into());
            shell.send_zones(command, "Forgotten. Agents ask again.");
        });
        on!(self, ui.on_repair_zones, |shell| {
            let command = ZonesCommand::Repair;
            shell.send_zones(command, "The last rules that worked are back.");
        });
        on!(self, ui.on_test_path, |shell, path| shell.test_path(&path));
    }

    fn send_zones(self: &Rc<Self>, command: ZonesCommand, done: &'static str) {
        self.send_then(Command::Zones(command), move |shell, answer| {
            if answer.is_ok() {
                shell.toast(done, Tone::Green);
            }
        });
    }

    /// Opening a whole drive or a system folder is asked about first.
    fn ask_zone(self: &Rc<Self>, path: String, zone: Zone) {
        if zone == Zone::Red {
            return self.set_zone(path, zone);
        }
        self.ask(Query::Place(path), move |shell, answer| {
            let Answer::Place(place) = answer else { return };
            if place.sensitive || (place.secrets && zone == Zone::Green) {
                shell.ask_user(Pending::Zone(place, zone));
            } else {
                shell.set_zone(place.path, zone);
            }
        });
    }

    pub(crate) fn set_zone(self: &Rc<Self>, path: String, zone: Zone) {
        self.send_zones(
            ZonesCommand::SetRule { path, zone },
            "Saved. Agents follow the new rule from their next action.",
        );
    }

    /// After a rule, a grant or something remembered has changed.
    pub(crate) fn show_zones(self: &Rc<Self>) {
        let ui = self.ui();
        let zones = self.store.borrow().zones.clone();
        ui.set_zone_problem(zones.problem.is_some());
        ui.set_zone_policy(ZonePolicy {
            trash: zones.policy.soft_delete,
            yellow_reads: zones.policy.yellow_reads_free,
            red_read_only: zones.policy.red_grants_read_only,
            lasts: lasts_id(zones.policy.red_grant_lasts).into(),
        });
        ui.set_zone_grants(model(zones.grants.iter().map(|grant| {
            let ops: Vec<_> = grant.ops.iter().map(|op| op.id()).collect();
            ZoneItem {
                id: grant.id.as_str().into(),
                text: slint::format!("{} may {} {}", grant.agent, ops.join(", "), grant.path),
                note: match &grant.until {
                    Until::At(end) => slint::format!(
                        "until {}",
                        end.to_zoned_datetime(TimeZone::system()).strftime("%H:%M")
                    ),
                    Until::Run(_) => "this run".into(),
                },
            }
        })));
        ui.set_zone_remembered(model(zones.remembered.iter().map(|known| ZoneItem {
            id: known.id.as_str().into(),
            text: slint::format!(
                "{} may {} {}",
                capital(&known.role),
                known.op.id(),
                known.path
            ),
            note: slint::format!("{} uses", known.used),
        })));
        if ui.get_page() != "zones" {
            return;
        }
        let rules = serde_json::json!({"rules": zones.rules, "policy": zones.policy});
        let rules = serde_json::to_string_pretty(&rules).unwrap_or_default();
        ui.set_zone_rules(rules.into());
        self.open_ways(&zones);
        let mut open: Vec<_> = self.zones.open.borrow().iter().cloned().collect();
        open.push(String::new());
        for folder in open {
            self.load_zones(folder);
        }
        let seen = ui.get_zone_seen().path;
        if !seen.is_empty() {
            self.see_zone(&seen);
        }
    }

    /// Opens the folders above each rule, so that every rule can be seen.
    fn open_ways(&self, zones: &Zones) {
        if self.zones.shown.replace(true) {
            return;
        }
        let mut open = self.zones.open.borrow_mut();
        for rule in &zones.rules {
            let above = Path::new(&rule.path).ancestors().skip(1);
            open.extend(above.map(|folder| folder.display().to_string()));
        }
        open.remove("");
    }

    fn toggle_zones(self: &Rc<Self>, path: &str) {
        if self.zones.open.borrow_mut().remove(path) {
            return self.show_zone_tree();
        }
        self.zones.open.borrow_mut().insert(path.to_owned());
        self.load_zones(path.to_owned());
    }

    fn load_zones(self: &Rc<Self>, path: String) {
        let folder = path.clone();
        self.ask_or(
            Query::Places(path.clone()),
            move |shell, answer| {
                if let Answer::Places(places) = answer {
                    shell.zones.folders.borrow_mut().insert(path, places);
                    shell.show_zone_tree();
                }
            },
            // It may be gone, or Windows does not let us in.
            move |shell, error| {
                shell.zones.open.borrow_mut().remove(&folder);
                shell.show_zone_tree();
                tracing::debug!(error, "folder not shown");
            },
        );
    }

    fn show_zone_tree(&self) {
        let mut rows = Vec::new();
        let (folders, open) = (self.zones.folders.borrow(), self.zones.open.borrow());
        add_rows(&mut rows, "", 0, &folders, &open);
        let old = self.ui().get_zone_rows();
        // The same rows with other lights keep the list where it is.
        match old.as_any().downcast_ref::<slint::VecModel<ZoneRow>>() {
            Some(old) if old.row_count() == rows.len() => {
                for (i, row) in rows.into_iter().enumerate() {
                    if old.row_data(i).as_ref() != Some(&row) {
                        old.set_row_data(i, row);
                    }
                }
            }
            _ => self.ui().set_zone_rows(model(rows)),
        }
    }

    fn see_zone(self: &Rc<Self>, path: &str) {
        self.ask(Query::Place(path.to_owned()), |shell, answer| {
            if let Answer::Place(place) = answer {
                shell.ui().set_zone_seen(seen(&place));
            }
        });
    }

    fn test_path(self: &Rc<Self>, path: &str) {
        self.ask_or(
            Query::Place(path.to_owned()),
            |shell, answer| {
                if let Answer::Place(place) = answer {
                    shell.ui().set_zone_tested(seen(&place));
                }
            },
            |shell, error| {
                shell.ui().set_zone_tested(ZoneSeen {
                    zone: "red".into(),
                    source: error.into(),
                    ..Default::default()
                });
            },
        );
    }
}

fn add_rows(
    rows: &mut Vec<ZoneRow>,
    folder: &str,
    depth: i32,
    folders: &HashMap<String, Vec<ZonedPath>>,
    open: &BTreeSet<String>,
) {
    for place in folders.get(folder).into_iter().flatten() {
        let is_open = open.contains(&place.path);
        rows.push(ZoneRow {
            path: place.path.as_str().into(),
            name: place.name.as_str().into(),
            zone: zone_id(place.zone).into(),
            source: match (&place.rule, place.own) {
                (_, true) => Default::default(),
                (Some(rule), _) => slint::format!("follows {rule}"),
                (None, _) if place.always => Default::default(),
                (None, _) => "default: locked".into(),
            },
            depth,
            open: is_open,
            own: place.own,
            always: place.always,
        });
        if is_open {
            add_rows(rows, &place.path, depth + 1, folders, open);
        }
    }
}

fn seen(place: &ZonedPath) -> ZoneSeen {
    ZoneSeen {
        path: place.path.as_str().into(),
        zone: zone_id(place.zone).into(),
        source: match (&place.rule, place.own) {
            _ if place.always => "Always locked".into(),
            (_, true) => "Has its own rule".into(),
            (Some(rule), _) => slint::format!("Follows {rule}"),
            (None, _) => "No rule matches, so the default applies: locked".into(),
        },
        own: place.own,
        always: place.always,
        sensitive: place.sensitive,
        secrets: place.secrets,
    }
}

fn capital(text: &str) -> String {
    let mut letters = text.chars();
    let first = letters.next().map(|c| c.to_ascii_uppercase());
    first.into_iter().chain(letters).collect()
}

fn lasts_id(lasts: Lasts) -> &'static str {
    match lasts {
        Lasts::Once => "once",
        Lasts::FiveMinutes => "5",
        Lasts::QuarterHour => "15",
        Lasts::Hour => "60",
        Lasts::Run => "run",
    }
}

pub(crate) fn zone_id(zone: Zone) -> &'static str {
    match zone {
        Zone::Green => "green",
        Zone::Yellow => "yellow",
        Zone::Red => "red",
    }
}

/// Anything unknown is locked.
fn zone_of(id: &str) -> Zone {
    match id {
        "green" => Zone::Green,
        "yellow" => Zone::Yellow,
        _ => Zone::Red,
    }
}
