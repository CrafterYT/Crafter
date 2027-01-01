//! Reads the user's values over the defaults, and changes one value at a time
//! without touching the user's comments.

use std::fs;
use std::io::{ErrorKind, Write};
use std::path::Path;

use crafter_core::{CrafterError, Result};
use toml_edit::{DocumentMut, Item, Table, TableLike, Value};

use crate::Settings;

const DEFAULTS: &str = include_str!("../defaults/settings.toml");

/// Reads `settings.toml`. A missing file means defaults; an invalid one is an error.
pub fn load_settings(path: &Path) -> Result<Settings> {
    resolve(&read_document(path)?, path)
}

/// One value as it is written, or its default.
pub fn current_setting(path: &Path, [section, name]: [&str; 2]) -> Option<Value> {
    let find = |document: &DocumentMut| {
        let table = document.get(section)?.as_table_like()?;
        table.get(name)?.as_value().cloned()
    };
    let user = read_document(path).ok();
    user.as_ref()
        .and_then(find)
        .or_else(|| find(&DEFAULTS.parse().ok()?))
}

/// Changes one value, for example `["profile", "active"]`, and saves the file. A section
/// inside another one is written with a dot.
/// An invalid value is refused and the file stays as it was.
pub fn set_setting(path: &Path, key: [&str; 2], value: impl Into<Value>) -> Result<Settings> {
    let mut document = read_document(path)?;
    let [section, name] = key;
    let mut table: &mut dyn TableLike = document.as_table_mut();
    for part in section.split('.') {
        table = table
            .entry(part)
            .or_insert_with(|| Item::Table(Table::new()))
            .as_table_like_mut()
            .ok_or_else(|| {
                CrafterError::app(format!("\"{section}\" in settings.toml is not a section."))
            })?;
    }
    let mut value = value.into();
    if let Some(old) = table.get(name).and_then(Item::as_value) {
        *value.decor_mut() = old.decor().clone();
    }
    table.insert(name, Item::Value(value));

    let settings = resolve(&document, path)?;
    write_document(path, &document)?;
    Ok(settings)
}

/// Saves a TOML file in one step, so it is never half written.
pub fn write_document(path: &Path, document: &DocumentMut) -> Result<()> {
    write_atomic(path, &document.to_string()).map_err(|e| {
        CrafterError::app(format!("Could not save {}.", path.display())).with_source(e)
    })
}

/// Reads a TOML file. A missing one is empty.
pub fn read_document(path: &Path) -> Result<DocumentMut> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => String::new(),
        Err(e) => {
            return Err(
                CrafterError::app(format!("Could not read {}.", path.display())).with_source(e),
            );
        }
    };
    // Notepad may save a byte order mark.
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    text.parse().map_err(|e| invalid(path, e))
}

fn resolve(user: &DocumentMut, path: &Path) -> Result<Settings> {
    let mut merged: DocumentMut = DEFAULTS
        .parse()
        .map_err(|e| CrafterError::app("The built-in settings are invalid.").with_source(e))?;
    merge(merged.as_table_mut(), user.as_table());
    let settings: Settings = toml_edit::de::from_document(merged).map_err(|e| invalid(path, e))?;
    match settings.problem() {
        Some(problem) => Err(invalid(path, problem)),
        None => Ok(settings),
    }
}

fn merge(base: &mut Table, over: &Table) {
    for (key, item) in over {
        match (base.get_mut(key), item) {
            (Some(Item::Table(base)), Item::Table(over)) => merge(base, over),
            _ => {
                base.insert(key, item.clone());
            }
        }
    }
}

fn invalid(path: &Path, reason: impl std::fmt::Display) -> CrafterError {
    CrafterError::app(format!("{} is not valid: {reason}", path.display()))
}

/// Writes beside the target, flushes, then replaces it in one step.
fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let temporary = path.with_extension("toml.tmp");
    let mut file = fs::File::create(&temporary)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DeviceProfile, ModelRoute};

    fn file(text: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        fs::write(&path, text).unwrap();
        (dir, path)
    }

    #[test]
    fn a_missing_file_gives_the_documented_defaults() {
        let settings = load_settings(Path::new("does-not-exist.toml")).unwrap();
        assert_eq!(settings.profile.active, DeviceProfile::Balanced);
        assert_eq!(settings.route.active, ModelRoute::Claude);
        assert_eq!(settings.task.budget_tokens, 150_000);
        assert_eq!(settings.task.budget_minutes, 30);
        assert_eq!(settings.steward.daily_runs, 6);
        assert_eq!(settings.steward.daily_tokens, 60_000);
        assert_eq!(
            settings.ui,
            crafter_core::preferences::UiPreferences::default()
        );
    }

    /// Windows uses up to 5.5 GB of the 8 GB on the weak PC, so everything must fit in 2 GB.
    #[test]
    fn featherweight_fits_in_its_memory_limit() {
        let limits = load_settings(Path::new("does-not-exist.toml"))
            .unwrap()
            .profiles
            .featherweight;
        let crafter_itself = 90;
        let sessions = limits.max_concurrent_sessions as u64 + 1; // Herald
        assert!(limits.total_memory_mb <= 2048);
        assert!(crafter_itself + sessions * limits.session_memory_cap_mb <= limits.total_memory_mb);
    }

    #[test]
    fn user_values_override_only_what_they_name() {
        let (_dir, path) =
            file("[profile]\nactive = \"featherweight\"\n[task]\nbudget_minutes = 5\n");
        let settings = load_settings(&path).unwrap();
        assert_eq!(settings.limits().max_concurrent_sessions, 1);
        assert_eq!(settings.task.budget_minutes, 5);
        assert_eq!(settings.task.budget_tokens, 150_000);
    }

    #[test]
    fn mistakes_are_reported_and_not_ignored() {
        for bad in [
            "[task]\nbudget_minuts = 5",
            "[profile]\nactive = \"turbo\"",
            "[task",
            "[events]\nqueue = 0",
        ] {
            let (_dir, path) = file(bad);
            let error = load_settings(&path).unwrap_err().to_string();
            assert!(error.contains("settings.toml is not valid"), "{error}");
        }
    }

    #[test]
    fn changing_a_value_keeps_comments_and_refuses_bad_values() {
        let original = "# mine\n[task]\nbudget_minutes = 5 # short\n";
        let (_dir, path) = file(original);
        assert!(set_setting(&path, ["profile", "active"], "turbo").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), original);

        let settings = set_setting(&path, ["task", "budget_minutes"], 9).unwrap();
        assert_eq!(settings.task.budget_minutes, 9);
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "# mine\n[task]\nbudget_minutes = 9 # short\n"
        );
        set_setting(&path, ["profile", "active"], "performance").unwrap();
        assert_eq!(
            load_settings(&path).unwrap().profile.active,
            DeviceProfile::Performance
        );
    }
}
