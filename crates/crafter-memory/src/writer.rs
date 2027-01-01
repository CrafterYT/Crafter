//! The only code that writes notes. It never overwrites what a person has changed.

use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Component, Path, PathBuf};

use crafter_core::{CrafterError, ErrorClass, Result};

use crate::vault::join;

const START: &str = "<!-- hive:index:start -->";
const END: &str = "<!-- hive:index:end -->";
const PROPOSAL: &str = ".hive-proposal";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Saved {
    Written,
    Unchanged,
    /// The user has edited the note. What Crafter wanted to write is in this file.
    Proposed(String),
}

/// Writes beside the target, flushes, then replaces it in one step.
pub(crate) fn replace(path: &Path, text: &str) -> std::io::Result<()> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let temporary = path.with_file_name(format!(".{name}.tmp"));
    let written = File::create(&temporary).and_then(|mut file| {
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    });
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written
}

/// Adds to the end and flushes.
pub(crate) fn append(path: &Path, text: &str) -> std::io::Result<()> {
    let mut file = OpenOptions::new().append(true).open(path)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()
}

/// `None` if there is no such file.
pub(crate) fn read(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => {
            Err(CrafterError::app(format!("Could not read {}.", path.display())).with_source(e))
        }
    }
}

/// Where a note is on the disk. Refuses everything outside Crafter's own folder.
pub(crate) fn locate(vault: &Path, subtree: &str, note: &str) -> Result<PathBuf> {
    let refused = || {
        CrafterError::new(
            ErrorClass::PermissionDenied,
            format!("{note} is not inside Crafter's own folder."),
        )
    };
    let relative = Path::new(note);
    let ordinary = |part: Component<'_>| match part {
        Component::Normal(name) => {
            let name = name.to_string_lossy();
            // Windows drops dots and spaces at the end, and `:` names a hidden stream.
            !name.ends_with(['.', ' ']) && !name.contains(':')
        }
        _ => false,
    };
    if !relative.components().all(ordinary) || !relative.starts_with(subtree) {
        return Err(refused());
    }
    let path = vault.join(relative);
    // A link inside the folder must not lead out of it.
    let inside = |path: &Path| {
        let own = fs::canonicalize(vault.join(subtree)).ok()?;
        let real = path.ancestors().find_map(|p| fs::canonicalize(p).ok())?;
        real.starts_with(own).then_some(())
    };
    inside(&path).ok_or_else(refused)?;
    Ok(path)
}

/// Not meant as protection against people who want two texts with the same hash.
pub(crate) fn hash(bytes: &[u8]) -> String {
    let hash = bytes
        .iter()
        .fold(0x6c62_272e_07bb_0142_62b8_2175_6295_c58d_u128, |hash, b| {
            (hash ^ u128::from(*b)).wrapping_mul(0x0100_0000_0000_0000_0000_013b)
        });
    format!("{hash:032x}")
}

/// Where a change to an edited note goes. `n` counts up when that one was edited as well.
pub(crate) fn proposal(note: &str, n: usize) -> String {
    let stem = note.strip_suffix(".md").unwrap_or(note);
    match n {
        1 => format!("{stem}{PROPOSAL}.md"),
        _ => format!("{stem}{PROPOSAL}-{n}.md"),
    }
}

pub(crate) fn is_proposal(note: &str) -> bool {
    note.contains(PROPOSAL)
}

/// One line of the list in `_index.md`.
pub(crate) struct Listed {
    pub(crate) name: String,
    pub(crate) title: String,
    pub(crate) summary: String,
    pub(crate) is_folder: bool,
}

pub(crate) fn list(folder: &str, items: &[Listed]) -> String {
    let mut out = format!("{START}\n");
    for item in items {
        let path = join(folder, &item.name);
        let target = if item.is_folder {
            format!("{path}/_index")
        } else {
            path.strip_suffix(".md").unwrap_or(&path).to_owned()
        };
        // These would end the link early.
        let title = item.title.replace(['|', '[', ']', '\n'], " ");
        out.push_str(&format!("- [[{target}|{}]]", title.trim()));
        if !item.summary.is_empty() {
            out.push_str(&format!(": {}", item.summary.replace('\n', " ")));
        }
        out.push('\n');
    }
    out.push_str(END);
    out
}

/// Changes only what is between the markers. Without markers the list goes to the end.
pub(crate) fn with_list(text: &str, list: &str) -> String {
    if let Some(start) = text.find(START)
        && let Some(length) = text[start..].find(END)
    {
        let end = start + length + END.len();
        return format!("{}{list}{}", &text[..start], &text[end..]);
    }
    let gap = if text.ends_with("\n\n") || text.is_empty() {
        ""
    } else if text.ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    };
    format!("{text}{gap}{list}\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_list_between_the_markers_changes() {
        let item = |title: &str| Listed {
            name: "a.md".into(),
            title: title.into(),
            summary: String::new(),
            is_folder: false,
        };
        let first = with_list("# Mine\n", &list("Hive", &[item("One")]));
        let edited = format!("{first}\nMy own words.\n");
        let second = with_list(&edited, &list("Hive", &[item("Two | [x]")]));
        assert_eq!(
            second,
            format!("# Mine\n\n{START}\n- [[Hive/a|Two    x]]\n{END}\n\nMy own words.\n")
        );
    }

    #[test]
    fn notes_stay_inside_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("Hive")).unwrap();
        fs::create_dir(dir.path().join("Mine")).unwrap();
        let ok = |note: &str| locate(dir.path(), "Hive", note).is_ok();
        assert!(ok("Hive/a/b.md"));
        for bad in [
            "Mine/a.md",
            "Hive/../Mine/a.md",
            "../x.md",
            "C:/x.md",
            "/x.md",
            "Hive/a.md:stream",
            "Hive./a.md",
            "Hive/a .md/b. ",
            "HiveX/a.md",
            "",
        ] {
            assert!(!ok(bad), "{bad}");
        }
    }

    #[test]
    fn a_failed_write_leaves_the_old_note() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.md");
        replace(&path, "old").unwrap();
        // The place for the new text is taken, as if the disk had failed.
        fs::create_dir(dir.path().join(".a.md.tmp")).unwrap();
        assert!(replace(&path, "new").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "old");
    }
}
