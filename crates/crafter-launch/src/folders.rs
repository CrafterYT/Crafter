//! The project folder and the ones before it.

use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

use crafter_core::{CrafterError, Result};
use toml_edit::{Array, Item, value};

use crate::table::File;

const MAX_RECENT: usize = 8;

pub(crate) struct Folders {
    file: File,
    /// The latest first.
    pub(crate) recent: Vec<String>,
    pub(crate) project: Option<String>,
}

impl Folders {
    pub(crate) fn open(path: PathBuf) -> (Self, Option<CrafterError>) {
        let (file, recent, problem) = File::open(path, |document| {
            let list = document.get("folders").and_then(Item::as_array);
            let texts = list.into_iter().flatten().filter_map(|v| v.as_str());
            Ok(texts.take(MAX_RECENT).map(str::to_owned).collect())
        });
        let folders = Self {
            file,
            recent,
            project: None,
        };
        (folders, problem)
    }

    /// Makes this the project folder.
    pub(crate) fn choose(&mut self, path: &str) -> Result<String> {
        let path = check(path)?;
        let same = |other: &String| other.to_lowercase() == path.to_lowercase();
        let mut recent = self.recent.clone();
        recent.retain(|other| !same(other));
        recent.insert(0, path.clone());
        recent.truncate(MAX_RECENT);
        self.project = Some(path.clone());
        self.recent = recent;
        // The folder is open even if the list cannot be saved.
        let list: Array = self.recent.iter().map(String::as_str).collect();
        if let Err(error) = self.file.change(|d| d["folders"] = value(list)) {
            tracing::warn!(%error, "recent folders not saved");
        }
        Ok(path)
    }
}

/// The full path, if this folder may be a project folder.
pub(crate) fn check(path: &str) -> Result<String> {
    let refuse = |why: &str| Err(CrafterError::app(format!("{path} {why}")));
    // `crafter "D:\My folder\"` arrives with a quote at its end: `\"` is one character to
    // the command line.
    let typed = path.trim().trim_end_matches('"');
    if typed.is_empty() {
        return Err(CrafterError::app("Choose a folder."));
    }
    let full = match std::path::absolute(typed) {
        Ok(full) if full.is_dir() => full,
        Ok(full) if full.exists() => return refuse("is not a folder."),
        _ => return refuse("does not exist or cannot be reached."),
    };
    // Looks through links, so that a link to Windows is not a way around the rules below.
    let real = std::fs::canonicalize(&full).unwrap_or_else(|_| full.clone());
    if [&full, &real].into_iter().any(|path| is_root(path)) {
        return refuse("is a whole drive. Choose a folder inside it.");
    }
    if is_system(&real) {
        return refuse("belongs to Windows or its programs. Choose another folder.");
    }
    // Without the `\` at the end.
    let tidy: PathBuf = full.components().collect();
    Ok(tidy.to_string_lossy().into_owned())
}

fn is_root(path: &Path) -> bool {
    !path
        .components()
        .any(|part| matches!(part, Component::Normal(_)))
}

fn is_system(path: &Path) -> bool {
    let inside = [
        "SystemRoot",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramW6432",
        "ProgramData",
    ];
    // The user's own folder as a whole holds sign-ins of every program.
    let exact = ["USERPROFILE", "APPDATA", "LOCALAPPDATA"];
    let real = |name: &&str| {
        let folder = std::env::var_os(name).filter(|folder| !folder.is_empty())?;
        std::fs::canonicalize(folder).ok()
    };
    let is_users =
        path.file_name() == Some(OsStr::new("Users")) && path.parent().is_some_and(is_root);
    is_users
        || inside.iter().filter_map(real).any(|f| path.starts_with(f))
        || exact.iter().filter_map(real).any(|f| path == f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unusual_names_are_kept_as_they_are() {
        let root = tempfile::tempdir().unwrap();
        for name in [
            "with space",
            "a & b",
            "100%PATH%",
            "it's (1)",
            "Übung 数学 🍒",
        ] {
            let folder = root.path().join(name);
            std::fs::create_dir(&folder).unwrap();
            let text = folder.to_str().unwrap();
            for typed in [
                text.to_owned(),
                format!("{text}\\"),
                format!("{text}\""),
                format!("{text}\\."),
            ] {
                assert_eq!(check(&typed).unwrap(), text, "{typed}");
            }
        }
    }

    #[test]
    fn long_paths_work() {
        let root = tempfile::tempdir().unwrap();
        let mut folder = std::fs::canonicalize(root.path()).unwrap();
        for _ in 0..8 {
            folder.push("a-rather-long-name-for-one-single-folder");
        }
        std::fs::create_dir_all(&folder).unwrap();
        let text = folder
            .to_str()
            .unwrap()
            .trim_start_matches(r"\\?\")
            .to_owned();
        assert!(text.len() > 300);
        assert_eq!(check(&text).unwrap(), text);
    }

    #[test]
    fn drives_and_system_folders_are_refused() {
        let system = std::env::var("SystemRoot").unwrap();
        let drive = &system[..3];
        let home = std::env::var("USERPROFILE").unwrap();
        for path in [
            drive,
            &system,
            &format!(r"{system}\System32"),
            &format!(r"{drive}Program Files"),
            &format!(r"{drive}Users"),
            &format!(r"{drive}Windows\..\WINDOWS"),
            &home,
            "",
            r"Z:\does\not\exist",
            r"\\localhost\no-such-share\folder",
        ] {
            assert!(check(path).is_err(), "{path}");
        }
        let file = tempfile::NamedTempFile::new().unwrap();
        assert!(check(file.path().to_str().unwrap()).is_err());
    }
}
