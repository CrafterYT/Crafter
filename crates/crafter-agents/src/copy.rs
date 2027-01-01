use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crafter_core::{CrafterError, Result};

/// A copy of a project in which another agent works. The project itself stays as it is until
/// its changes were accepted.
#[derive(Debug)]
pub struct Copy {
    project: PathBuf,
    pub folder: PathBuf,
    /// The files as they were, by their path below the project.
    before: BTreeMap<PathBuf, Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// In the project.
    pub path: PathBuf,
    pub before: Option<Vec<u8>>,
    /// `None`: it was deleted.
    pub after: Option<Vec<u8>>,
}

/// Made by tools, and large.
const LEFT_OUT: [&str; 12] = [
    ".git",
    "node_modules",
    "target",
    ".venv",
    "venv",
    "__pycache__",
    "dist",
    "build",
    ".next",
    ".idea",
    ".vs",
    ".gradle",
];
const MOST_FILES: usize = 20_000;
const LARGEST: u64 = 2 << 20;
/// All files are kept in memory for the comparison.
const MOST_BYTES: usize = 200 << 20;

fn failed(e: std::io::Error) -> CrafterError {
    CrafterError::app("The project could not be copied.").with_source(e)
}

fn walk(
    root: &Path,
    inside: &Path,
    may_leave: &dyn Fn(&Path) -> bool,
    found: &mut BTreeMap<PathBuf, Vec<u8>>,
    bytes: &mut usize,
) -> Result<()> {
    for entry in std::fs::read_dir(root.join(inside)).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let kind = entry.file_type().map_err(failed)?;
        let name = entry.file_name();
        let below = inside.join(&name);
        // A link can lead out of the project.
        if kind.is_symlink() || !may_leave(&root.join(&below)) {
            continue;
        }
        if kind.is_dir() {
            let is_made = LEFT_OUT
                .iter()
                .any(|known| name.eq_ignore_ascii_case(known));
            if !is_made {
                walk(root, &below, may_leave, found, bytes)?;
            }
        } else if entry.metadata().map_err(failed)?.len() <= LARGEST {
            let text = std::fs::read(root.join(&below)).map_err(failed)?;
            *bytes += text.len();
            if found.len() >= MOST_FILES || *bytes > MOST_BYTES {
                let text = "This project is too large to be copied for another agent.";
                return Err(CrafterError::app(text));
            }
            found.insert(below, text);
        }
    }
    Ok(())
}

impl Copy {
    /// `may_leave` says which places may be seen by the other agent. The rest is left out.
    pub fn make(
        project: &Path,
        folder: PathBuf,
        may_leave: &dyn Fn(&Path) -> bool,
    ) -> Result<Self> {
        let mut before = BTreeMap::new();
        walk(project, Path::new(""), may_leave, &mut before, &mut 0)?;
        if folder.exists() {
            std::fs::remove_dir_all(&folder).map_err(failed)?;
        }
        std::fs::create_dir_all(&folder).map_err(failed)?;
        for (path, bytes) in &before {
            let path = folder.join(path);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(failed)?;
            }
            std::fs::write(path, bytes).map_err(failed)?;
        }
        Ok(Self {
            project: project.to_owned(),
            folder,
            before,
        })
    }

    /// What is different now.
    pub fn changes(&self) -> Result<Vec<Change>> {
        let mut now = BTreeMap::new();
        walk(&self.folder, Path::new(""), &|_| true, &mut now, &mut 0)?;
        let mut changes = Vec::new();
        for (path, before) in &self.before {
            let after = now.remove(path);
            if after.as_ref() != Some(before) {
                changes.push(Change {
                    path: self.project.join(path),
                    before: Some(before.clone()),
                    after,
                });
            }
        }
        changes.extend(now.into_iter().map(|(path, after)| Change {
            path: self.project.join(path),
            before: None,
            after: Some(after),
        }));
        Ok(changes)
    }
}

impl Change {
    /// The file in the project is still the one that was copied.
    pub fn fits(&self) -> bool {
        std::fs::read(&self.path).ok() == self.before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_stay_here_and_changes_come_back() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        std::fs::create_dir_all(project.join("src")).unwrap();
        std::fs::create_dir_all(project.join("node_modules/x")).unwrap();
        let write = |path: &str, text: &str| std::fs::write(project.join(path), text).unwrap();
        write("src/a.rs", "a");
        write("src/b.rs", "b");
        write(".env", "KEY=1");
        write("node_modules/x/i.js", "x");
        let allowed = |path: &Path| !path.ends_with(".env");
        let copy = Copy::make(&project, dir.path().join("copy"), &allowed).unwrap();
        assert!(copy.folder.join("src/a.rs").exists());
        assert!(!copy.folder.join(".env").exists() && !copy.folder.join("node_modules").exists());
        assert!(copy.changes().unwrap().is_empty());

        std::fs::write(copy.folder.join("src/a.rs"), "a2").unwrap();
        std::fs::remove_file(copy.folder.join("src/b.rs")).unwrap();
        std::fs::write(copy.folder.join("new.txt"), "n").unwrap();
        let changes = copy.changes().unwrap();
        let brief: Vec<_> = changes
            .iter()
            .map(|one| (one.before.is_some(), one.after.is_some(), one.fits()))
            .collect();
        assert_eq!(
            brief,
            [(true, true, true), (true, false, true), (false, true, true)]
        );
        // The project itself did not change, until the user does something there.
        assert_eq!(
            std::fs::read_to_string(project.join("src/a.rs")).unwrap(),
            "a"
        );
        write("src/a.rs", "mine");
        assert!(!changes[0].fits());
    }
}
