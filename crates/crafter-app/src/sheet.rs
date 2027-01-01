//! The settings that are shown as plain rows. The window knows how to draw a row, and
//! nothing about what it means.

use std::path::Path;

use crafter_config::{current_setting, set_setting};
use crafter_core::{CrafterError, Result};
use serde_json::{Value, json};
use toml_edit::{Array, Value as Toml};

struct Row {
    page: &'static str,
    /// `switch`, `field` or `profile`.
    kind: &'static str,
    key: [&'static str; 2],
    name: &'static str,
    note: &'static str,
    /// Counts at once. The others are read when Crafter starts.
    live: bool,
}

const fn row(
    page: &'static str,
    kind: &'static str,
    key: [&'static str; 2],
    name: &'static str,
    note: &'static str,
) -> Row {
    Row {
        page,
        kind,
        key,
        name,
        note,
        live: false,
    }
}

const fn live(row: Row) -> Row {
    Row { live: true, ..row }
}

/// A row that is not a plain setting.
pub(crate) fn line(page: &str, kind: &str, id: &str, name: &str, note: &str, value: &str) -> Value {
    json!({"page": page, "kind": kind, "id": id, "name": name, "note": note,
        "value": value, "on": value == "true"})
}

static ROWS: [Row; 18] = [
    live(row(
        "herald",
        "field",
        ["herald", "name"],
        "Name",
        "What your assistant is called, and what it calls itself.",
    )),
    row(
        "herald",
        "field",
        ["herald", "idle_close_minutes"],
        "Close an idle talk after",
        "Minutes without a message. The next message then starts a new session, which takes a moment longer.",
    ),
    row(
        "herald",
        "switch",
        ["self_profile", "propose_facts"],
        "Suggest facts about you",
        "The evening job may propose what it noticed. Nothing is kept before you accept it in the Inbox.",
    ),
    row(
        "claude",
        "field",
        ["runtime", "claude"],
        "Path of claude.exe",
        "Empty: Crafter looks for it.",
    ),
    row(
        "schedule",
        "field",
        ["steward", "daily_runs"],
        "Background sessions per day",
        "",
    ),
    row(
        "schedule",
        "field",
        ["steward", "daily_tokens"],
        "Background tokens per day",
        "Estimated.",
    ),
    row(
        "schedule",
        "field",
        ["steward", "max_minutes_per_run"],
        "Longest background session",
        "In minutes.",
    ),
    row(
        "journal",
        "field",
        ["journal", "idle_seconds"],
        "Stop counting after",
        "Seconds without mouse or keyboard.",
    ),
    row(
        "journal",
        "field",
        ["journal", "private_apps"],
        "Apps that are never named",
        "Program names with commas between them, such as mybank.exe. Their time counts as private.",
    ),
    row(
        "journal",
        "field",
        ["journal", "raw_retention_days"],
        "Keep the raw record for",
        "In days. The daily notes stay.",
    ),
    row(
        "performance",
        "profile",
        ["profile", "active"],
        "Device profile",
        "Featherweight is for PCs with 8 GB of memory: one agent at a time, a still or simple orb, and less than 2 GB for everything.",
    ),
    live(row(
        "pc",
        "switch",
        ["pc", "hand"],
        "The Hand may use this PC",
        "It can open apps, click and type for a task you give it with /hand. It pauses when you use the mouse or the keyboard, never types passwords, and stays out of full-screen apps.",
    )),
    live(row(
        "pc",
        "switch",
        ["pc", "press_enter"],
        "Full permissions in ChatGPT and Claude",
        "After /ask wrote your prompt there, Crafter also presses Enter. Both companies limit automatic use of their apps, so this may put your account at risk. Off: you press Enter.",
    )),
    live(row(
        "pc",
        "field",
        ["pc", "risky_words"],
        "Words that need your yes",
        "A click on something with one of these words in its name waits for you.",
    )),
    live(row(
        "pc",
        "field",
        ["pc", "domains"],
        "Websites the browser may always open",
        "Such as github.com. All others need your yes, unless your request names them.",
    )),
    row(
        "logs",
        "field",
        ["logs", "level"],
        "How much is written down",
        "error, warn, info, debug or trace.",
    ),
    row(
        "logs",
        "field",
        ["logs", "session_retention_days"],
        "Keep the logs of sessions for",
        "In days.",
    ),
    row(
        "logs",
        "field",
        ["trash", "retention_days"],
        "Keep deleted files for",
        "In days.",
    ),
];

fn as_text(value: &Toml) -> String {
    match value {
        Toml::String(text) => text.value().clone(),
        Toml::Array(list) => {
            let words = list.iter().filter_map(Toml::as_str);
            words.collect::<Vec<_>>().join(", ")
        }
        other => other.clone().decorated("", "").to_string(),
    }
}

/// `text` in the form that the setting has now.
fn parse(text: &str, now: &Toml) -> Option<Toml> {
    Some(match now {
        Toml::Boolean(_) => text.parse::<bool>().ok()?.into(),
        Toml::Integer(_) => text.trim().parse::<i64>().ok().filter(|n| *n >= 0)?.into(),
        Toml::Array(_) => {
            let words = text.split(',').map(str::trim);
            Toml::Array(words.filter(|word| !word.is_empty()).collect::<Array>())
        }
        _ => text.trim().into(),
    })
}

pub(crate) fn rows(settings: &Path) -> Vec<Value> {
    let rows = ROWS.iter().map(|row| {
        let value = current_setting(settings, row.key).map(|value| as_text(&value));
        let value = value.unwrap_or_default();
        let note = match row.live {
            true => row.note.to_owned(),
            false => format!("{} Counts from the next start.", row.note).trim().to_owned(),
        };
        json!({"page": row.page, "kind": row.kind, "id": format!("set:{}.{}", row.key[0], row.key[1]),
            "name": row.name, "note": note, "on": value == "true", "value": value})
    });
    rows.collect()
}

/// What the user calls the voice in the chat.
pub(crate) fn assistant(settings: &Path) -> String {
    let name = current_setting(settings, ["herald", "name"]).map(|name| as_text(&name));
    let name: String = name.unwrap_or_default().trim().chars().take(40).collect();
    if name.is_empty() {
        return "Crafter".into();
    }
    name
}

/// Whether it counts at once.
pub(crate) fn set(settings: &Path, id: &str, value: &str) -> Result<bool> {
    let known = |row: &&Row| id == format!("{}.{}", row.key[0], row.key[1]);
    let row = ROWS.iter().find(known);
    let row = row.ok_or_else(|| CrafterError::app("There is no such setting."))?;
    let now = current_setting(settings, row.key);
    let value = now.and_then(|now| parse(value, &now));
    let value = value.ok_or_else(|| CrafterError::app("This needs a whole number."))?;
    set_setting(settings, row.key, value)?;
    Ok(row.live)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crafter_config::load_settings;

    #[test]
    fn every_row_can_be_shown_and_changed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        for row in rows(&path) {
            let id = row["id"]
                .as_str()
                .unwrap()
                .strip_prefix("set:")
                .unwrap()
                .to_owned();
            let value = row["value"].as_str().unwrap();
            set(&path, &id, value).unwrap_or_else(|error| panic!("{id}: {error}"));
        }
        assert!(set(&path, "pc.hand", "true").unwrap());
        assert!(!set(&path, "steward.daily_runs", " 3 ").unwrap());
        set(&path, "pc.domains", "a.com, b.com,").unwrap();
        let settings = load_settings(&path).unwrap();
        assert!(settings.pc.hand && settings.steward.daily_runs == 3);
        assert_eq!(settings.pc.domains, ["a.com", "b.com"]);
        assert!(set(&path, "steward.daily_runs", "many").is_err());
        assert!(set(&path, "profile.active", "fast").is_err());
        assert!(set(&path, "vault.path", "C:/").is_err());
    }
}
