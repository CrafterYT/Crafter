//! File work that Crafter does itself for an agent. Each function asks the gate again and
//! looks a second time where the path leads after the file is open.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use crafter_core::zones::{Op, Outcome};
use crafter_core::{CrafterError, ErrorClass, Result};
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

use crate::gate::{Ask, Asker, Gate};
use crate::places::Place;
use crate::rules::replace;

const ABOUT: &str = ".crafter-trash.json";

fn denied(text: impl Into<String>) -> CrafterError {
    CrafterError::new(ErrorClass::PermissionDenied, text)
}

/// Fails unless the gate allows it now. Asking the user happens before this.
fn pass(gate: &Gate, ask: &Ask, op: Op) -> Result<Place> {
    let ask = Ask { op, ..ask.clone() };
    match gate.check(&ask) {
        (decision, Some(place)) if decision.outcome == Outcome::Allow => Ok(place),
        (decision, _) => Err(denied(decision.reason)),
    }
}

fn still(place: &Place) -> Result<()> {
    match Place::resolve(place.as_str(), None)? == *place {
        true => Ok(()),
        false => Err(denied("The path leads somewhere else now.")),
    }
}

fn failed(what: &str, place: &Path, e: std::io::Error) -> CrafterError {
    CrafterError::app(format!("{} was not {what}.", place.display())).with_source(e)
}

/// Reads at most `limit` bytes.
pub fn read(gate: &Gate, ask: &Ask, limit: u64) -> Result<Vec<u8>> {
    let place = pass(gate, ask, Op::Read)?;
    let file = fs::File::open(place.as_path()).map_err(|e| failed("read", place.as_path(), e))?;
    still(&place)?;
    let mut bytes = Vec::new();
    file.take(limit)
        .read_to_end(&mut bytes)
        .map_err(|e| failed("read", place.as_path(), e))?;
    Ok(bytes)
}

pub fn write(gate: &Gate, ask: &Ask, bytes: &[u8]) -> Result<()> {
    let there = gate
        .check(ask)
        .1
        .is_some_and(|place| place.as_path().exists());
    let place = pass(gate, ask, if there { Op::Edit } else { Op::Create })?;
    write_to(&place, bytes)
}

/// Writes to a place that the gate has just allowed.
pub fn write_to(place: &Place, bytes: &[u8]) -> Result<()> {
    if let Some(folder) = place.parent() {
        fs::create_dir_all(folder.as_path()).map_err(|e| failed("saved", place.as_path(), e))?;
    }
    still(place)?;
    replace(place.as_path(), bytes).map_err(|e| failed("saved", place.as_path(), e))
}

/// What is written beside a file in the trash.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Trashed {
    pub from: String,
    pub by: String,
    pub at: Timestamp,
}

/// Moves into `trash`, or deletes for good if the user switched the trash off. Returns
/// where it is now.
pub fn delete(gate: &Gate, ask: &Ask, trash: &Path, now: Timestamp) -> Result<Option<PathBuf>> {
    let place = pass(gate, ask, Op::Delete)?;
    delete_at(gate, &place, &ask.who, trash, now)
}

/// Deletes at a place that the gate has just allowed.
pub fn delete_at(
    gate: &Gate,
    place: &Place,
    who: &Asker,
    trash: &Path,
    now: Timestamp,
) -> Result<Option<PathBuf>> {
    let path = place.as_path();
    still(place)?;
    let lost = |e| failed("deleted", path, e);
    if !gate.policy().soft_delete {
        let done = match path.is_dir() {
            true => fs::remove_dir_all(path),
            false => fs::remove_file(path),
        };
        return done.map(|()| None).map_err(lost);
    }
    let name = path
        .file_name()
        .ok_or_else(|| denied("A whole drive cannot be deleted."))?;
    let day = trash.join(now.to_zoned_datetime(TimeZone::system()).date().to_string());
    fs::create_dir_all(&day).map_err(lost)?;
    let mut target = day.join(name);
    let mut n = 2;
    while target.exists() || beside(&target).exists() {
        target = day.join(format!("{n}-{}", name.to_string_lossy()));
        n += 1;
    }
    let about = Trashed {
        from: place.to_string(),
        by: who.agent.to_string(),
        at: now,
    };
    let about = serde_json::to_vec_pretty(&about).map_err(|e| lost(e.into()))?;
    replace(&beside(&target), &about).map_err(lost)?;
    if let Err(e) = fs::rename(path, &target) {
        let _ = fs::remove_file(beside(&target));
        return Err(lost(e));
    }
    Ok(Some(target))
}

fn beside(target: &Path) -> PathBuf {
    let mut name = target.file_name().unwrap_or_default().to_owned();
    name.push(ABOUT);
    target.with_file_name(name)
}

/// The user takes something back out of the trash.
pub fn restore(target: &Path) -> Result<PathBuf> {
    let about = fs::read(beside(target)).map_err(|e| failed("restored", target, e))?;
    let about: Trashed =
        serde_json::from_slice(&about).map_err(|e| failed("restored", target, e.into()))?;
    let from = PathBuf::from(about.from);
    if from.exists() {
        return Err(CrafterError::app(format!(
            "Not restored, because {} exists again.",
            from.display()
        )));
    }
    if let Some(folder) = from.parent() {
        fs::create_dir_all(folder).map_err(|e| failed("restored", target, e))?;
    }
    fs::rename(target, &from).map_err(|e| failed("restored", target, e))?;
    let _ = fs::remove_file(beside(target));
    Ok(from)
}

/// Deletes the days that are older than `days`. Touches only folders named like a day.
pub fn purge(trash: &Path, days: u32, now: Timestamp) -> Result<u32> {
    let today = now.to_zoned_datetime(TimeZone::system()).date();
    let Ok(folders) = fs::read_dir(trash) else {
        return Ok(0);
    };
    let mut gone = 0;
    for folder in folders.flatten() {
        let name = folder.file_name();
        let Some(day) = name.to_str().and_then(|name| name.parse::<Date>().ok()) else {
            continue;
        };
        let age = (today - day).get_days();
        if folder.file_type().is_ok_and(|kind| kind.is_dir()) && i64::from(age) > i64::from(days) {
            fs::remove_dir_all(folder.path()).map_err(|e| failed("emptied", &folder.path(), e))?;
            gone += 1;
        }
    }
    Ok(gone)
}
