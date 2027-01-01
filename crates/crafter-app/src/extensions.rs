//! Plugins and skills of Claude Code (build spec, section 29). Plugins are changed only with
//! Claude Code's own commands. A skill is a folder with a `SKILL.md`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crafter_core::clock::{Clock, SystemClock};
use crafter_core::{CrafterError, Result};
use crafter_memory::{Field, Memory};
use crafter_runtime::claude_code::run;
use serde_json::Value;

/// A skill has a handful of files. More is something else.
const MOST_FILES: usize = 100;
const LONGEST: u64 = 1 << 20;
const PATIENCE: Duration = Duration::from_secs(120);
/// Files that Windows or a shell would run.
const PROGRAMS: [&str; 17] = [
    "exe", "dll", "bat", "cmd", "ps1", "psm1", "sh", "bash", "py", "js", "mjs", "ts", "rb", "pl",
    "vbs", "msi", "jar",
];

/// One that the user looks at before it is installed.
struct Checked {
    folder: PathBuf,
    name: String,
    text: String,
    files: Vec<PathBuf>,
    /// What in it could run.
    runs: Vec<String>,
    trusted: bool,
}

#[derive(Default)]
struct State {
    /// `None` until the user wants to see them.
    plugins: Option<Vec<Value>>,
    checked: Option<Checked>,
}

pub(crate) struct Extensions {
    /// The user's `.claude`.
    home: PathBuf,
    program: Option<PathBuf>,
    /// Where each skill that Crafter installed came from.
    origins: PathBuf,
    state: Mutex<State>,
}

fn failed(what: &str, e: std::io::Error) -> CrafterError {
    CrafterError::app(format!("The skill was not {what}.")).with_source(e)
}

/// `name` and `description` as Claude Code reads them.
fn head(text: &str) -> Option<(String, String)> {
    let note = crafter_memory::Note::parse(text);
    let (name, about) = (note.text("name"), note.text("description"));
    let is_name = |name: &str| {
        let fits = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        !name.is_empty() && name.len() <= 64 && name.chars().all(fits)
    };
    (is_name(name) && !about.is_empty()).then(|| (name.to_owned(), about.to_owned()))
}

/// The commands that Claude Code would run by itself while it reads the text, and code blocks
/// for a shell.
fn commands(text: &str) -> bool {
    let marks = [
        "!`",
        "```sh",
        "```bash",
        "```powershell",
        "```cmd",
        "```!",
        "allowed-tools",
    ];
    marks.iter().any(|mark| text.contains(mark))
}

fn files(folder: &Path, inside: &Path, found: &mut Vec<PathBuf>) -> Result<()> {
    for entry in std::fs::read_dir(folder.join(inside)).map_err(|e| failed("read", e))? {
        let entry = entry.map_err(|e| failed("read", e))?;
        let kind = entry.file_type().map_err(|e| failed("read", e))?;
        let path = inside.join(entry.file_name());
        if kind.is_symlink() || found.len() >= MOST_FILES {
            let text = "This folder has links or too many files for a skill.";
            return Err(CrafterError::app(text));
        }
        match kind.is_dir() {
            true => files(folder, &path, found)?,
            false => found.push(path),
        }
    }
    Ok(())
}

fn row(kind: &str, id: String, name: &str, note: &str, value: &str) -> Value {
    crate::sheet::line("extensions", kind, &id, name, note, value)
}

fn asks(mut row: Value, confirm: String) -> Value {
    row["confirm"] = confirm.into();
    row
}

impl Extensions {
    pub(crate) fn new(program: Option<PathBuf>, origins: PathBuf) -> Self {
        let other = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from);
        let usual = || PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default());
        Self {
            home: other.unwrap_or_else(|| usual().join(".claude")),
            program,
            origins,
            state: Mutex::default(),
        }
    }

    pub(crate) fn knows(id: &str) -> bool {
        ["ext-", "plugin-", "skill-", "draft-"]
            .iter()
            .any(|start| id.starts_with(start))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn origins(&self) -> BTreeMap<String, String> {
        let text = std::fs::read_to_string(&self.origins).unwrap_or_default();
        serde_json::from_str(&text).unwrap_or_default()
    }

    fn place(&self, scope: &str, project: Option<&Path>) -> Result<PathBuf> {
        let base = match scope {
            "user" => self.home.clone(),
            _ => project
                .ok_or_else(|| CrafterError::app("No folder is open."))?
                .join(".claude"),
        };
        Ok(base.join("skills"))
    }

    /// Reads nothing before the user has asked for it.
    pub(crate) fn rows(&self, project: Option<&Path>, memory: Option<&Memory>) -> Vec<Value> {
        let state = self.state();
        let mut rows = Vec::new();
        for (path, note) in memory.map(drafts).into_iter().flatten() {
            let title = note.text("title").to_owned();
            rows.push(row(
                "head",
                format!("draft:{path}"),
                &title,
                "Accepted in your Inbox",
                "Draft",
            ));
            rows.push(row(
                "info",
                format!("draft-text:{path}"),
                "SKILL.md",
                note.body.trim(),
                "",
            ));
            for (scope, label) in scopes(project) {
                let name = format!("Install {label}");
                let install = row(
                    "button",
                    format!("draft-install:{scope}:{path}"),
                    &name,
                    "",
                    "Install",
                );
                rows.push(asks(
                    install,
                    "The text above is written to your Claude Code.".into(),
                ));
            }
        }
        let note = "Asks Claude Code for its plugins and looks into its skills folder.";
        rows.push(row(
            "button",
            "ext-look".into(),
            "Plugins and skills",
            note,
            "Show them",
        ));
        if let Some(plugins) = &state.plugins {
            rows.push(row(
                "head",
                "plugins".into(),
                "Plugins",
                "Changes count for new sessions.",
                "",
            ));
            for plugin in plugins {
                let text = |name: &str| plugin[name].as_str().unwrap_or_default();
                let (id, scope) = (text("id"), text("scope"));
                let note = format!("Version {}, {scope}", text("version"));
                let on = (plugin["enabled"] == true).to_string();
                rows.push(row(
                    "switch",
                    format!("plugin-on:{scope}:{id}"),
                    id,
                    &note,
                    &on,
                ));
                let remove = row(
                    "danger",
                    format!("plugin-remove:{scope}:{id}"),
                    id,
                    "",
                    "Remove",
                );
                rows.push(asks(remove, format!("Claude Code uninstalls {id}.")));
            }
            let origins = self.origins();
            for (scope, label) in scopes(project) {
                let Ok(place) = self.place(scope, project) else {
                    continue;
                };
                let name = format!("Skills {label}");
                rows.push(row(
                    "head",
                    format!("skills:{scope}"),
                    &name,
                    &place.display().to_string(),
                    "",
                ));
                for (name, about) in installed(&place) {
                    let path = place.join(&name).display().to_string();
                    let from = origins
                        .get(&path)
                        .map_or("Not installed by Crafter", String::as_str);
                    let about: String = about.chars().take(200).collect();
                    let note = format!("{about}\nFrom: {from}");
                    let id = format!("skill-remove:{scope}:{name}");
                    let ask = "The folder moves to crafter-removed-skills in your .claude folder, \
                        so you can take it back.";
                    rows.push(asks(row("danger", id, &name, &note, "Remove"), ask.into()));
                }
            }
        }
        rows.push(row(
            "head",
            "skill-new".into(),
            "Install a skill from a folder",
            "",
            "",
        ));
        let note = "The folder with its SKILL.md. Crafter shows you what is in it first.";
        rows.push(row("field", "skill-check".into(), "Folder", note, ""));
        if let Some(checked) = &state.checked {
            let list = checked.files.iter().map(|file| file.display().to_string());
            let list = list.collect::<Vec<_>>().join(", ");
            rows.push(row(
                "info",
                "skill-files".into(),
                &checked.name,
                &list,
                "Checked",
            ));
            rows.push(row(
                "info",
                "skill-text".into(),
                "SKILL.md",
                &checked.text,
                "",
            ));
            if !checked.runs.is_empty() {
                let note = format!("It can run things on your PC: {}", checked.runs.join(", "));
                let on = checked.trusted.to_string();
                rows.push(row(
                    "switch",
                    "skill-trust".into(),
                    "I have read these and trust them",
                    &note,
                    &on,
                ));
            }
            for (scope, label) in scopes(project) {
                let id = format!("skill-install:{scope}");
                let ask = format!("The skill {} is copied to your Claude Code.", checked.name);
                rows.push(asks(
                    row("button", id, &format!("Install {label}"), "", "Install"),
                    ask,
                ));
            }
        }
        rows
    }

    pub(crate) async fn act(
        &self,
        id: &str,
        value: &str,
        project: Option<&Path>,
        memory: Option<&Memory>,
    ) -> Result<()> {
        let (verb, rest) = id.split_once(':').unwrap_or((id, ""));
        let (scope, name) = rest.split_once(':').unwrap_or((rest, ""));
        match verb {
            "ext-look" => self.look().await?,
            "plugin-on" => {
                let verb = if value == "true" { "enable" } else { "disable" };
                self.plugin(&[verb, name, "--scope", scope]).await?;
                self.look().await?;
                let state = self.state();
                let mut plugins = state.plugins.iter().flatten();
                let now = plugins.find(|one| one["id"] == name && one["scope"] == scope);
                if now.is_none_or(|now| (now["enabled"] == true) != (value == "true")) {
                    return Err(CrafterError::app("Claude Code did not change it."));
                }
            }
            "plugin-remove" => {
                self.plugin(&["uninstall", name, "--scope", scope, "-y"])
                    .await?;
                self.look().await?;
            }
            "skill-remove" => self.remove(&self.place(scope, project)?, name)?,
            "skill-check" => self.state().checked = Some(check(Path::new(value.trim()))?),
            "skill-trust" => {
                if let Some(checked) = &mut self.state().checked {
                    checked.trusted = value == "true";
                }
            }
            "skill-install" => {
                let place = self.place(scope, project)?;
                let mut state = self.state();
                let checked = state.checked.as_ref();
                let checked = checked.ok_or_else(|| CrafterError::app("Check a folder first."))?;
                if !checked.runs.is_empty() && !checked.trusted {
                    let text =
                        "This skill can run things. Read them, then say that you trust them.";
                    return Err(CrafterError::app(text));
                }
                // What was shown is what gets installed.
                if check(&checked.folder)?.text != checked.text {
                    return Err(CrafterError::app("The folder has changed. Check it again."));
                }
                let read = |file: &PathBuf| {
                    let bytes = std::fs::read(checked.folder.join(file));
                    Ok((file.clone(), bytes.map_err(|e| failed("read", e))?))
                };
                let files = checked.files.iter().map(read).collect::<Result<Vec<_>>>()?;
                let from = checked.folder.display().to_string();
                self.install(&place, &checked.name, &files, &from)?;
                state.checked = None;
            }
            "draft-install" => {
                let memory = memory.ok_or_else(|| CrafterError::app("No vault is connected."))?;
                let mut note = memory.read(name)?;
                let text = note.body.trim().to_owned() + "\n";
                let (skill, _) = head(&text).ok_or_else(|| {
                    CrafterError::app("The draft needs a name and a description.")
                })?;
                let place = self.place(scope, project)?;
                let files = [(PathBuf::from("SKILL.md"), text.into_bytes())];
                self.install(&place, &skill, &files, &format!("your work, {name}"))?;
                note.set("status", Field::Text("installed".into()));
                memory.save(name, &note)?;
            }
            _ => return Err(CrafterError::app("There is no such setting.")),
        }
        Ok(())
    }

    async fn plugin(&self, args: &[&str]) -> Result<String> {
        let program = self.program.as_ref();
        let program = program.ok_or_else(|| CrafterError::app("Claude Code was not found."))?;
        let args = [&["plugin"], args].concat();
        let said = tokio::time::timeout(PATIENCE, run(program, &args)).await;
        let said = said.ok().flatten();
        said.ok_or_else(|| CrafterError::app("Claude Code did not answer."))
    }

    async fn look(&self) -> Result<()> {
        let list = self.plugin(&["list", "--json"]).await?;
        let list: Vec<Value> = serde_json::from_str(&list).map_err(|e| {
            CrafterError::app("Crafter does not understand this Claude Code's list of plugins.")
                .with_source(e)
        })?;
        self.state().plugins = Some(list);
        Ok(())
    }

    fn install(
        &self,
        place: &Path,
        name: &str,
        files: &[(PathBuf, Vec<u8>)],
        from: &str,
    ) -> Result<()> {
        let target = place.join(name);
        if target.exists() {
            let text = format!("There is a skill {name} already. Remove it first.");
            return Err(CrafterError::app(text));
        }
        let write = || -> std::io::Result<()> {
            for (file, bytes) in files {
                let path = target.join(file);
                std::fs::create_dir_all(path.parent().unwrap_or(&target))?;
                std::fs::write(path, bytes)?;
            }
            Ok(())
        };
        write().map_err(|e| {
            let _ = std::fs::remove_dir_all(&target);
            failed("installed", e)
        })?;
        let mut origins = self.origins();
        let at = SystemClock.now().strftime("%Y-%m-%d");
        origins.insert(target.display().to_string(), format!("{from} ({at})"));
        let text = serde_json::to_string_pretty(&origins).unwrap_or_default();
        std::fs::write(&self.origins, text).map_err(|e| failed("noted down", e))
    }

    fn remove(&self, place: &Path, name: &str) -> Result<()> {
        if !installed(place).iter().any(|(known, _)| known == name) {
            return Err(CrafterError::app("There is no such skill."));
        }
        let removed = place.with_file_name("crafter-removed-skills");
        let at = SystemClock.now().strftime("%Y%m%d-%H%M%S");
        std::fs::create_dir_all(&removed)
            .and_then(|()| std::fs::rename(place.join(name), removed.join(format!("{name}-{at}"))))
            .map_err(|e| failed("removed", e))
    }
}

fn scopes(project: Option<&Path>) -> impl Iterator<Item = (&'static str, &'static str)> {
    let here = project.map(|_| ("project", "in the open folder"));
    [("user", "for all your projects")].into_iter().chain(here)
}

/// Proposals that were accepted and wait for their place.
fn drafts(memory: &Memory) -> Vec<(String, crafter_memory::Note)> {
    let mut all = crafter_self::notes(memory, &memory.path("05-Inbox/Proposals/Skills"));
    all.retain(|(_, note)| note.text("status") == "accepted");
    all
}

/// Names and descriptions.
fn installed(place: &Path) -> Vec<(String, String)> {
    let folders = std::fs::read_dir(place).into_iter().flatten().flatten();
    let mut all: Vec<_> = folders
        .filter_map(|folder| {
            let text = std::fs::read_to_string(folder.path().join("SKILL.md")).ok()?;
            let about = crafter_memory::Note::parse(&text)
                .text("description")
                .to_owned();
            Some((folder.file_name().into_string().ok()?, about))
        })
        .collect();
    all.sort();
    all
}

fn check(folder: &Path) -> Result<Checked> {
    let main = folder.join("SKILL.md");
    let size = std::fs::metadata(&main).map(|about| about.len());
    if !folder.is_absolute() || size.is_err() {
        return Err(CrafterError::app("There is no SKILL.md in this folder."));
    }
    if size.is_ok_and(|size| size > LONGEST) {
        return Err(CrafterError::app("This SKILL.md is too long."));
    }
    let text = std::fs::read_to_string(&main).map_err(|e| failed("read", e))?;
    let (name, _) = head(&text).ok_or_else(|| {
        CrafterError::app("SKILL.md needs a name and a description at its start.")
    })?;
    let mut all = Vec::new();
    files(folder, Path::new(""), &mut all)?;
    let is_program = |file: &&PathBuf| {
        let kind = file
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        // Without an ending it can be a script for a shell.
        kind.is_empty() || PROGRAMS.contains(&kind.as_str())
    };
    let mut runs: Vec<_> = all
        .iter()
        .filter(is_program)
        .map(|file| file.display().to_string())
        .collect();
    if commands(&text) {
        runs.push("commands in SKILL.md".into());
    }
    Ok(Checked {
        folder: folder.to_owned(),
        name,
        text,
        files: all,
        runs,
        trusted: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SKILL: &str = "---\nname: tidy-notes\ndescription: Tidies notes\n---\n# Steps\n";

    #[tokio::test]
    async fn a_skill_is_shown_checked_and_can_be_taken_back() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join(".claude");
        let source = dir.path().join("source");
        std::fs::create_dir_all(source.join("scripts")).unwrap();
        std::fs::write(source.join("SKILL.md"), SKILL).unwrap();
        std::fs::write(source.join("scripts/go.py"), "print()").unwrap();
        let all = Extensions {
            home: home.clone(),
            ..Extensions::new(None, dir.path().join("origins.json"))
        };
        let act = async |id: &str, value: &str| all.act(id, value, None, None).await;
        assert!(!Extensions::knows("set:pc.hand"));
        assert!(act("skill-install:user", "").await.is_err());
        assert!(act("skill-check", "C:/nowhere").await.is_err());
        act("skill-check", &source.display().to_string())
            .await
            .unwrap();
        let rows = serde_json::to_string(&all.rows(None, None)).unwrap();
        assert!(rows.contains("go.py") && rows.contains("# Steps"));
        // It can run something, so one click is not enough.
        assert!(act("skill-install:user", "").await.is_err());
        act("skill-trust", "true").await.unwrap();
        std::fs::write(source.join("SKILL.md"), format!("{SKILL}more")).unwrap();
        assert!(act("skill-install:user", "").await.is_err());
        std::fs::write(source.join("SKILL.md"), SKILL).unwrap();
        act("skill-install:user", "").await.unwrap();
        assert!(home.join("skills/tidy-notes/scripts/go.py").is_file());
        assert!(all.origins().values().next().unwrap().contains("source"));
        assert!(act("skill-remove:user:../x", "").await.is_err());
        act("skill-remove:user:tidy-notes", "").await.unwrap();
        assert!(!home.join("skills/tidy-notes").exists());
        assert_eq!(
            std::fs::read_dir(home.join("crafter-removed-skills"))
                .unwrap()
                .count(),
            1
        );
        assert!(act("ext-look", "").await.is_err());
    }
}
