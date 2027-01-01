//! One file with the user's settings, shortcuts, Launch items and zones (build spec, section
//! 45.2). A restore is prepared while Crafter runs and takes place at its next start, when
//! nothing else holds these files.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crafter_config::{Paths, load_settings};
use crafter_core::clock::{Clock, SystemClock};
use crafter_core::redact::Redactor;
use crafter_core::{CrafterError, Result};
use crafter_memory::Memory;
use serde::{Deserialize, Serialize};
use toml_edit::DocumentMut;

const FILES: [(&str, &str); 4] = [
    ("settings.toml", "Settings"),
    ("keybinds.toml", "Shortcuts"),
    ("launch.toml", "Launch items"),
    (ZONES, "Zones"),
];
const ZONES: &str = "permissions.json";
const LONGEST: u64 = 4 << 20;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Backup {
    /// The version of this format.
    crafter_backup: u32,
    at: String,
    files: BTreeMap<String, String>,
    /// Only their names. The notes are in the vault.
    playbooks: Vec<String>,
}

fn failed(e: std::io::Error) -> CrafterError {
    CrafterError::app("The backup was not written.").with_source(e)
}

fn waiting(paths: &Paths) -> PathBuf {
    paths.config.join("restore.json")
}

fn write(path: &Path, backup: &Backup) -> Result<()> {
    let text = serde_json::to_string_pretty(backup).unwrap_or_default();
    std::fs::write(path, text).map_err(failed)
}

impl Backup {
    fn new(paths: &Paths, memory: Option<&Memory>) -> Self {
        let redactor = Redactor::default();
        let read = |(name, _): &(&str, &str)| {
            let text = std::fs::read_to_string(paths.config.join(name)).ok()?;
            Some(((*name).to_owned(), redactor.redact(&text).into_owned()))
        };
        let notes = memory
            .map(|memory| crafter_self::notes_below(memory, &memory.path("08-Playbooks")))
            .unwrap_or_default();
        Self {
            crafter_backup: 1,
            at: SystemClock.now().to_string(),
            files: FILES.iter().filter_map(read).collect(),
            playbooks: notes
                .iter()
                .map(|(_, note)| note.text("title").to_owned())
                .collect(),
        }
    }

    fn read(path: &Path) -> Result<Self> {
        let size = std::fs::metadata(path).map(|about| about.len());
        if !size.is_ok_and(|size| size <= LONGEST) {
            return Err(CrafterError::app("This backup cannot be read."));
        }
        let text = std::fs::read(path).map_err(failed)?;
        let backup: Self = serde_json::from_slice(&text)
            .map_err(|e| CrafterError::app("This is not a backup of Crafter.").with_source(e))?;
        let known = |name: &String| FILES.iter().any(|(file, _)| file == name);
        if backup.crafter_backup != 1 || !backup.files.keys().all(known) {
            return Err(CrafterError::app(
                "This backup is from another version of Crafter.",
            ));
        }
        Ok(backup)
    }
}

/// Writes one into a folder and returns its path.
pub(crate) fn save(paths: &Paths, memory: Option<&Memory>, folder: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(folder).map_err(failed)?;
    let at = SystemClock.now().strftime("%Y-%m-%d-%H%M%S");
    let path = folder.join(format!("crafter-{at}.json"));
    write(&path, &Backup::new(paths, memory))?;
    Ok(path)
}

/// What a restore would do.
#[derive(Debug)]
pub(crate) struct Plan {
    backup: Backup,
    pub(crate) changes: Vec<String>,
    /// Places in which agents could do more than now.
    pub(crate) looser: Vec<String>,
}

/// `section.name` and the value of each setting.
fn values(text: &str) -> BTreeMap<String, String> {
    fn walk(before: &str, table: &toml_edit::Table, all: &mut BTreeMap<String, String>) {
        for (name, item) in table {
            let name = format!("{before}{name}");
            match item.as_table() {
                Some(table) => walk(&format!("{name}."), table, all),
                None => drop(all.insert(name, item.to_string().trim().to_owned())),
            }
        }
    }
    let mut all = BTreeMap::new();
    if let Ok(document) = text.parse::<DocumentMut>() {
        walk("", document.as_table(), &mut all);
    }
    all
}

pub(crate) fn plan(paths: &Paths, file: &Path) -> Result<Plan> {
    let mut backup = Backup::read(file)?;
    let damaged = |name: &str| CrafterError::app(format!("{name} in this backup is damaged."));
    let mut changes = Vec::new();
    let mut looser = Vec::new();
    for (name, label) in FILES {
        let Some(text) = backup.files.get(name) else {
            continue;
        };
        let now = std::fs::read_to_string(paths.config.join(name)).unwrap_or_default();
        if *text == now {
            backup.files.remove(name);
            continue;
        }
        if name == ZONES {
            looser = crafter_permissions::looser(now.as_bytes(), text.as_bytes())
                .ok_or_else(|| damaged(label))?;
            changes.push(format!("{label}: replaced"));
            continue;
        }
        if text.parse::<DocumentMut>().is_err() {
            return Err(damaged(label));
        }
        if name != "settings.toml" {
            changes.push(format!("{label}: replaced"));
            continue;
        }
        let (old, new) = (values(&now), values(text));
        let names: std::collections::BTreeSet<_> = old.keys().chain(new.keys()).collect();
        for name in names {
            let of = |all: &BTreeMap<String, String>| {
                all.get(name).cloned().unwrap_or_else(|| "usual".into())
            };
            if of(&old) != of(&new) {
                changes.push(format!("{name}: {} becomes {}", of(&old), of(&new)));
            }
        }
    }
    Ok(Plan {
        backup,
        changes,
        looser,
    })
}

impl Plan {
    /// Without `looser_too` the zones stay as they are if any of them would open up.
    pub(crate) fn prepare(mut self, paths: &Paths, looser_too: bool) -> Result<()> {
        if !self.looser.is_empty() && !looser_too {
            self.backup.files.remove(ZONES);
        }
        write(&waiting(paths), &self.backup)
    }
}

/// At the start of Crafter, before anything is read. What was there is saved first.
pub(crate) fn restore(paths: &Paths) -> Result<bool> {
    let file = waiting(paths);
    if !file.is_file() {
        return Ok(false);
    }
    let result = (|| {
        let backup = Backup::read(&file)?;
        write(
            &paths.config.join("before-restore.json"),
            &Backup::new(paths, None),
        )?;
        // A settings file that Crafter cannot start with is found before it counts.
        if let Some(text) = backup.files.get("settings.toml") {
            let trial = paths.config.join("restore-trial.toml");
            std::fs::write(&trial, text).map_err(failed)?;
            let loaded = load_settings(&trial);
            let _ = std::fs::remove_file(&trial);
            loaded?;
        }
        for (name, text) in &backup.files {
            let target = paths.config.join(name);
            let new = target.with_added_extension("tmp");
            std::fs::write(&new, text)
                .and_then(|()| std::fs::rename(&new, &target))
                .map_err(failed)?;
        }
        Ok(true)
    })();
    // Whatever happened, it is not tried at each start.
    let _ = std::fs::remove_file(&file);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_backup_comes_back_and_looser_zones_need_a_yes() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::under(dir.path());
        std::fs::create_dir_all(&paths.config).unwrap();
        let put = |name: &str, text: &str| {
            std::fs::write(paths.config.join(name), text).unwrap();
        };
        let get = |name: &str| std::fs::read_to_string(paths.config.join(name)).unwrap();
        let zones = |zone: &str| {
            format!(r#"{{"version":1,"rules":[{{"path":"D:\\Work","zone":"{zone}"}}]}}"#)
        };
        put("settings.toml", "[pc]\nhand = true\n");
        put(
            "keybinds.toml",
            "# key sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789\n",
        );
        put(ZONES, &zones("green"));
        let file = save(&paths, None, &dir.path().join("kept")).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains("abcdefghijklmnop"), "{text}");

        put("settings.toml", "[pc]\nhand = false\n");
        put(ZONES, &zones("red"));
        let wanted = plan(&paths, &file).unwrap();
        assert!(
            wanted
                .changes
                .contains(&"pc.hand: false becomes true".to_owned())
        );
        assert_eq!(wanted.looser, [r"D:\Work"]);
        wanted.prepare(&paths, false).unwrap();
        assert!(restore(&paths).unwrap());
        assert_eq!(get("settings.toml"), "[pc]\nhand = true\n");
        assert_eq!(get(ZONES), zones("red"));
        assert!(!restore(&paths).unwrap());

        plan(&paths, &file).unwrap().prepare(&paths, true).unwrap();
        assert!(restore(&paths).unwrap());
        assert_eq!(get(ZONES), zones("green"));

        std::fs::write(
            &file,
            r#"{"crafter_backup":1,"at":"","files":{"../x":""},"playbooks":[]}"#,
        )
        .unwrap();
        assert!(plan(&paths, &file).is_err());
    }
}
