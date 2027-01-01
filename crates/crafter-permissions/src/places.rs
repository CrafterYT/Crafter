//! One function that turns any way to write a path into the one place it means.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crafter_core::{CrafterError, ErrorClass, Result};

/// A file or folder after short names, dots and links are gone. Equal places are equal
/// here no matter how they were written.
#[derive(Debug, Clone)]
pub struct Place {
    /// `D:` or `\\server\share`, then the names. This one ignores upper and lower case.
    key: String,
    shown: String,
}

impl Place {
    /// Follows links and refuses whatever cannot be followed. A path that does not exist
    /// yet is where its nearest existing folder really is.
    pub fn resolve(text: &str, base: Option<&Place>) -> Result<Self> {
        let written = Self::read(text, base)?;
        let mut existing = PathBuf::from(&written.shown);
        let mut missing = Vec::new();
        let real = loop {
            match std::fs::canonicalize(&existing) {
                Ok(real) => break real,
                Err(e) if is_missing(&e) && !is_there(&existing) => {}
                // A link into nothing, or something Windows does not let us look at.
                Err(e) => return Err(refuse("Crafter cannot tell where it leads").with_source(e)),
            }
            let name = existing
                .file_name()
                .map(|n| n.to_string_lossy().into_owned());
            let (Some(name), true) = (name, existing.pop()) else {
                return Err(refuse("its drive is not there"));
            };
            missing.push(name);
        };
        let Some(real) = real.to_str() else {
            return Err(refuse("its name is not valid text"));
        };
        let real = Self::read(real, None)?;
        Ok(missing
            .iter()
            .rev()
            .fold(real, |place, name| place.join(name)))
    }

    /// The path as it is written, without looking at the disk.
    pub fn read(text: &str, base: Option<&Place>) -> Result<Self> {
        if text.trim().is_empty() {
            return Err(refuse("it is empty"));
        }
        if text.chars().any(char::is_control) {
            return Err(refuse("it contains hidden characters"));
        }
        let (text, exact) = match text.strip_prefix(r"\\?\") {
            Some(rest) => (rest.to_owned(), true),
            None => (text.replace('/', r"\"), false),
        };
        let server = match text.get(..4) {
            Some(start) if exact && start.eq_ignore_ascii_case(r"UNC\") => Some(&text[4..]),
            _ if exact => None,
            _ => text.strip_prefix(r"\\"),
        };
        let (root, rest) = if let Some(address) = server {
            network(address)?
        } else {
            match text.as_bytes() {
                [drive, b':', b'\\', ..] if drive.is_ascii_alphabetic() => {
                    let drive = drive.to_ascii_uppercase() as char;
                    (Self::root(format!("{drive}:")), &text[3..])
                }
                [_, b':', ..] => return Err(refuse("it does not say in which folder it is")),
                _ if exact || text.starts_with(r"\??\") => return Err(refuse("it is a device")),
                [first, ..] => {
                    let base = base.ok_or_else(|| refuse("it has no drive"))?;
                    match first {
                        b'\\' => (base.top(), text.as_str()),
                        _ => (base.clone(), text.as_str()),
                    }
                }
                [] => return Err(refuse("it is empty")),
            }
        };
        let mut place = root;
        for name in rest.split('\\') {
            match name {
                "" => {}
                "." | ".." if exact => return Err(refuse("a dot means nothing in it")),
                "." => {}
                ".." => place = place.parent().unwrap_or(place),
                name => {
                    check(name)?;
                    place = place.join(name);
                }
            }
        }
        Ok(place)
    }

    fn root(name: String) -> Self {
        let key = fold(&name);
        let shown = match name.len() {
            2 => name + r"\",
            _ => name,
        };
        Self { key, shown }
    }

    fn join(&self, name: &str) -> Self {
        Self {
            key: format!(r"{}\{}", self.key, fold(name)),
            shown: format!(r"{}\{name}", self.shown.trim_end_matches('\\')),
        }
    }

    /// The folder it is in. Nothing for a drive.
    pub fn parent(&self) -> Option<Self> {
        if self.is_root() {
            return None;
        }
        let key = self.key.rsplit_once('\\')?.0.to_owned();
        let shown = self.shown.rsplit_once('\\')?.0.to_owned();
        let shown = if key.len() == 2 { shown + r"\" } else { shown };
        Some(Self { key, shown })
    }

    fn top(&self) -> Self {
        let mut top = self.clone();
        while let Some(parent) = top.parent() {
            top = parent;
        }
        top
    }

    pub fn is_root(&self) -> bool {
        match self.key.strip_prefix(r"\\") {
            Some(address) => address.matches('\\').count() == 1,
            None => self.key.len() == 2,
        }
    }

    /// Whether `other` is this place or inside it. `D:\Vault` is not around `D:\Vault2`.
    pub fn covers(&self, other: &Self) -> bool {
        let rest = other.key.strip_prefix(&self.key);
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('\\'))
    }

    /// How deep it is. Among rules around the same place, the deepest one counts.
    pub(crate) fn depth(&self) -> usize {
        self.key.matches('\\').count()
    }

    /// Its names below the drive, in capitals.
    pub(crate) fn names(&self) -> impl Iterator<Item = &str> {
        self.key.split('\\').skip(1)
    }

    pub fn as_str(&self) -> &str {
        &self.shown
    }

    pub fn as_path(&self) -> &Path {
        Path::new(&self.shown)
    }
}

impl PartialEq for Place {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl Eq for Place {}

impl PartialOrd for Place {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Place {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.key.cmp(&other.key)
    }
}

impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.shown)
    }
}

fn refuse(why: &str) -> CrafterError {
    CrafterError::new(
        ErrorClass::PermissionDenied,
        format!("This path stays locked because {why}."),
    )
}

fn is_missing(e: &std::io::Error) -> bool {
    matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

/// Also true for a link into nothing, and when Windows refuses to say.
fn is_there(path: &Path) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(_) => true,
        Err(e) => !is_missing(&e),
    }
}

fn network(address: &str) -> Result<(Place, &str)> {
    let mut parts = address.splitn(3, '\\');
    let (Some(server), Some(share)) = (parts.next(), parts.next()) else {
        return Err(refuse("it names no shared folder"));
    };
    if matches!(server, "." | "?") {
        return Err(refuse("it is a device"));
    }
    check(server)?;
    check(share)?;
    // `\\localhost\C$` is a second name for the whole drive.
    if share.ends_with('$') {
        return Err(refuse("it is a hidden share"));
    }
    let root = Place::root(format!(r"\\{server}\{share}"));
    Ok((root, parts.next().unwrap_or_default()))
}

fn check(name: &str) -> Result<()> {
    if name.is_empty() || name.contains([':', '*', '?', '"', '<', '>', '|', '/']) {
        return Err(refuse("it contains characters that names cannot have"));
    }
    // Windows drops them, so the name would mean another file.
    if name.ends_with(['.', ' ']) {
        return Err(refuse("a name in it ends with a dot or a space"));
    }
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let stem = stem.to_ascii_uppercase();
    let numbered = |device| {
        stem.strip_prefix(device).is_some_and(|n: &str| {
            let mut n = n.chars();
            matches!(
                (n.next(), n.next()),
                (Some('0'..='9' | '¹' | '²' | '³'), None)
            )
        })
    };
    let named = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];
    if named.contains(&stem.as_str()) || numbered("COM") || numbered("LPT") {
        return Err(refuse("it is a device"));
    }
    Ok(())
}

/// Like Windows compares names: one character at a time.
fn fold(text: &str) -> String {
    text.chars()
        .map(|c| {
            let mut upper = c.to_uppercase();
            match (upper.next(), upper.next()) {
                (Some(one), None) => one,
                _ => c,
            }
        })
        .collect()
}

/// Fills in `~` and `%NAME%`. Only for paths the user typed.
pub fn expand(text: &str) -> String {
    let text = text.trim().trim_matches('"');
    let text = match text.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with(['\\', '/']) => {
            format!("%USERPROFILE%{rest}")
        }
        _ => text.to_owned(),
    };
    let mut parts = text.split('%');
    let mut out = parts.next().unwrap_or_default().to_owned();
    while let Some(name) = parts.next() {
        match (std::env::var(name), parts.next()) {
            (Ok(value), Some(after)) => out = out + &value + after,
            (_, Some(after)) => out = format!("{out}%{name}%{after}"),
            (_, None) => out = format!("{out}%{name}"),
        }
    }
    out
}

/// Whole drives, folders of Windows and of all programs, and the user's own folder.
pub fn is_sensitive(place: &Place) -> bool {
    let named = [
        "SystemRoot",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramData",
        "USERPROFILE",
    ];
    let mut named = named
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .filter_map(|path| Place::read(&path, None).ok());
    place.is_root()
        || named.any(|folder| {
            folder == *place || place.covers(&folder) || {
                // Inside the user's folder are the projects. Inside the others is Windows.
                let user = std::env::var("USERPROFILE").unwrap_or_default();
                folder.as_str() != user && folder.covers(place)
            }
        })
}

/// Whether files that look like passwords or keys lie directly in the folder.
pub fn holds_secrets(place: &Place) -> bool {
    let Ok(files) = std::fs::read_dir(place.as_path()) else {
        return false;
    };
    let mut files = files.flatten().take(2000);
    files.any(|file| is_secret(&file.file_name().to_string_lossy()))
}

/// Whether a file with this name usually has passwords or keys in it.
pub fn is_secret(name: &str) -> bool {
    let name = name.to_lowercase();
    let example = name.ends_with(".example") || name.ends_with(".sample");
    let ends = [".pem", ".key", ".pfx", ".p12", ".kdbx", ".ppk"];
    let starts = [
        ".env",
        "id_rsa",
        "id_ed25519",
        "id_ecdsa",
        "credentials",
        "secrets",
    ];
    !example
        && !name.ends_with(".pub")
        && (ends.iter().any(|end| name.ends_with(end))
            || starts.iter().any(|start| name.starts_with(start)))
}
