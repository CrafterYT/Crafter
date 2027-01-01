use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crafter_core::{CrafterError, Result};
use windows::Win32::System::Com::{
    COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, KF_FLAG_DEFAULT,
    SHGetKnownFolderItem, SIGDN, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, w};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    pub name: String,
    pub path: PathBuf,
}

const DEEPEST: usize = 4;

fn collect(folder: &Path, depth: usize, found: &mut BTreeMap<String, PathBuf>) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            if depth < DEEPEST {
                collect(&path, depth + 1, found);
            }
        } else if path
            .extension()
            .is_some_and(|kind| kind.eq_ignore_ascii_case("lnk"))
            && let Some(name) = path.file_stem()
        {
            found
                .entry(name.to_string_lossy().into_owned())
                .or_insert(path);
        }
    }
}

/// What Windows itself lists as apps. The ones from the Store are only there.
#[allow(unsafe_code)]
fn from_windows(found: &mut BTreeMap<String, PathBuf>) -> windows::core::Result<()> {
    let text = |item: &IShellItem, kind: SIGDN| -> windows::core::Result<String> {
        // SAFETY: the text belongs to us and is given back once, after it was copied.
        unsafe {
            let text = item.GetDisplayName(kind)?;
            let copy = text.to_string();
            CoTaskMemFree(Some(text.0.cast()));
            Ok(copy?)
        }
    };
    // SAFETY: COM runs on this thread while the folder and its items live, and `one` outlives
    // each call that fills it.
    unsafe {
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
        let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        loop {
            let mut one = [None];
            let is_end = items.Next(&mut one, None).is_err();
            let [Some(item)] = one else { return Ok(()) };
            let name = text(&item, SIGDN_NORMALDISPLAY)?;
            let id = text(&item, SIGDN_PARENTRELATIVEPARSING)?;
            let path = Path::new(r"shell:AppsFolder").join(id);
            found.entry(name).or_insert(path);
            if is_end {
                return Ok(());
            }
        }
    }
}

/// The one that is meant by `name`: the same name, else one that begins with it, else one that
/// contains it.
pub fn find<'a>(apps: &'a [App], name: &str) -> Option<&'a App> {
    let name = name.to_lowercase();
    let rank = |app: &App| {
        let app = app.name.to_lowercase();
        match app.find(&name)? {
            _ if app.contains("uninstall") => None,
            _ if app == name => Some((0, app.len())),
            0 => Some((1, app.len())),
            _ => Some((2, app.len())),
        }
    };
    let ranked = apps.iter().filter_map(|app| Some((rank(app)?, app)));
    ranked.min_by_key(|(rank, _)| *rank).map(|(_, app)| app)
}

/// The user's own names first, then what is in the Start menu.
pub fn apps(own: &BTreeMap<String, String>) -> Vec<App> {
    let mut found: BTreeMap<String, PathBuf> = own
        .iter()
        .map(|(name, path)| (name.clone(), path.into()))
        .collect();
    for base in ["APPDATA", "ProgramData"] {
        if let Some(base) = std::env::var_os(base) {
            let menu = Path::new(&base).join(r"Microsoft\Windows\Start Menu\Programs");
            collect(&menu, 0, &mut found);
        }
    }
    // SAFETY: each call that worked is taken back once, after the last use on this thread.
    #[allow(unsafe_code)]
    unsafe {
        let has_com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        if let Err(error) = from_windows(&mut found) {
            tracing::warn!(%error, "the apps of the Store are not in the list");
        }
        if has_com {
            CoUninitialize();
        }
    }
    found
        .into_iter()
        .map(|(name, path)| App { name, path })
        .collect()
}

#[allow(unsafe_code)]
pub fn open(app: &App) -> Result<()> {
    let path = HSTRING::from(app.path.as_path());
    // SAFETY: all texts outlive the call.
    let code = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &path,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    match code.0 as usize {
        // So Windows says that it worked.
        33.. => Ok(()),
        code => Err(CrafterError::app(format!(
            "{} could not be opened ({code}).",
            app.name
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_closest_name_is_meant() {
        let app = |name: &str| App {
            name: name.into(),
            path: PathBuf::new(),
        };
        let all = [
            "Uninstall Spotify",
            "Spotify Widget",
            "Spotify",
            "Google Chrome",
        ]
        .map(app);
        let found = |name: &str| find(&all, name).map(|app| app.name.as_str());
        assert_eq!(found("spotify"), Some("Spotify"));
        assert_eq!(found("chrome"), Some("Google Chrome"));
        assert_eq!(found("Spotify W"), Some("Spotify Widget"));
        assert_eq!(found("paint"), None);
    }

    #[test]
    fn windows_lists_its_apps() {
        let all = apps(&BTreeMap::new());
        println!("{} apps", all.len());
        let from_store = |app: &App| app.path.starts_with("shell:AppsFolder");
        assert!(all.iter().any(from_store));
    }
}
