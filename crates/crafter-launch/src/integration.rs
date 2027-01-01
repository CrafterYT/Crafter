//! Crafter's entries in Windows (build spec, sections 33.3 and 45): the right-click menu, the
//! PATH, shortcuts, and the start with Windows. The installer and Settings both use this.
//! Everything belongs to the current user, so no admin rights are needed.

#![allow(unsafe_code)] // The registry and shortcuts are reached through Windows itself.

use std::ffi::c_void;
use std::path::{Path, PathBuf};

use crafter_core::{CrafterError, Result};
use windows::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, LPARAM, WIN32_ERROR, WPARAM,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize, IPersistFile,
};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_EXPAND_SZ, REG_SZ, REG_VALUE_TYPE, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ,
    RRF_RT_REG_SZ, RegDeleteKeyValueW, RegDeleteTreeW, RegGetValueW, RegSetKeyValueW,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Programs, IShellLinkW, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
    ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
};
use windows::core::{HSTRING, Interface, w};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    /// "Open with Crafter" for folders.
    Menu,
    /// The `crafter` command.
    Path,
    StartMenu,
    Desktop,
    /// Crafter starts with Windows, in the tray.
    Autostart,
}

impl Entry {
    pub const ALL: [Self; 5] = [
        Self::Menu,
        Self::Path,
        Self::StartMenu,
        Self::Desktop,
        Self::Autostart,
    ];

    /// Its name in commands and rows.
    pub fn id(self) -> &'static str {
        match self {
            Self::Menu => "menu",
            Self::Path => "path",
            Self::StartMenu => "start-menu",
            Self::Desktop => "desktop",
            Self::Autostart => "autostart",
        }
    }

    pub fn of(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|entry| entry.id() == id)
    }
}

const MENUS: [&str; 2] = [
    r"Software\Classes\Directory\shell\Crafter",
    r"Software\Classes\Directory\Background\shell\Crafter",
];
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// The entries of the Crafter in one folder.
pub struct Integration {
    app: PathBuf,
    /// Before each key. Only tests use one.
    below: String,
    /// The folders for shortcuts in tests.
    shortcuts: Option<PathBuf>,
}

fn failed(what: &str) -> impl Fn(windows::core::Error) -> CrafterError {
    move |e| CrafterError::app(format!("Windows did not change {what}.")).with_source(e)
}

fn check(code: WIN32_ERROR, what: &str) -> Result<()> {
    if code == ERROR_SUCCESS || code == ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    code.ok().map_err(failed(what))
}

/// The text of a value as it is, without filling in variables such as `%USERPROFILE%`.
fn read(key: &str, name: &str) -> Option<(String, REG_VALUE_TYPE)> {
    let (key, name) = (HSTRING::from(key), HSTRING::from(name));
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
    let (mut size, mut kind) = (0, REG_VALUE_TYPE::default());
    // SAFETY: without a buffer Windows only writes the size, into a live variable.
    let code = unsafe {
        let size = Some(&raw mut size);
        RegGetValueW(HKEY_CURRENT_USER, &key, &name, flags, None, None, size)
    };
    if code != ERROR_SUCCESS {
        return None;
    }
    let mut text = vec![0_u16; (size as usize).div_ceil(2)];
    // SAFETY: the buffer has at least `size` bytes, and all pointers outlive the call.
    let code = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            &name,
            flags,
            Some(&raw mut kind),
            Some(text.as_mut_ptr().cast::<c_void>()),
            Some(&raw mut size),
        )
    };
    let end = text
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(text.len());
    // Text that is not Unicode would come back damaged, so it counts as unreadable.
    let text = String::from_utf16(&text[..end]).ok()?;
    (code == ERROR_SUCCESS).then_some((text, kind))
}

fn write(key: &str, name: &str, text: &str, kind: REG_VALUE_TYPE, what: &str) -> Result<()> {
    let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let size = u32::try_from(units.len() * 2).unwrap_or(u32::MAX);
    let (key, name) = (HSTRING::from(key), HSTRING::from(name));
    let data = Some(units.as_ptr().cast::<c_void>());
    // SAFETY: `data` points to `size` bytes that outlive the call.
    check(
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &key, &name, kind.0, data, size) },
        what,
    )
}

fn remove_value(key: &str, name: &str, what: &str) -> Result<()> {
    let (key, name) = (HSTRING::from(key), HSTRING::from(name));
    // SAFETY: both texts outlive the call.
    check(
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &key, &name) },
        what,
    )
}

fn remove_key(key: &str, what: &str) -> Result<()> {
    let key = HSTRING::from(key);
    // SAFETY: the text outlives the call.
    check(unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &key) }, what)
}

fn is_same(part: &str, folder: &str) -> bool {
    let plain = |text: &str| {
        let text = text.trim().trim_matches('"').trim_end_matches(['\\', '/']);
        text.to_lowercase()
    };
    plain(part) == plain(folder)
}

fn with_folder(path: &str, folder: &str) -> String {
    // A PATH that ends with `;` still does afterwards, so that taking it out leaves no trace.
    match path {
        "" => folder.to_owned(),
        _ if path.ends_with(';') => format!("{path}{folder};"),
        _ => format!("{path};{folder}"),
    }
}

fn without_folder(path: &str, folder: &str) -> String {
    let mut kept = String::new();
    for part in path.split_inclusive(';') {
        if is_same(part.trim_end_matches(';'), folder) {
            if !part.ends_with(';') {
                kept.pop();
            }
        } else {
            kept.push_str(part);
        }
    }
    kept
}

impl Integration {
    /// `app` is `crafter.exe`.
    pub fn new(app: PathBuf) -> Self {
        Self {
            app,
            below: String::new(),
            shortcuts: None,
        }
    }

    fn key(&self, key: &str) -> String {
        format!("{}{key}", self.below)
    }

    fn bin(&self) -> String {
        let folder = self.app.parent().unwrap_or(Path::new(""));
        folder.join("bin").display().to_string()
    }

    fn line(&self, rest: &str) -> String {
        format!("\"{}\"{rest}", self.app.display())
    }

    fn shortcut(&self, entry: Entry) -> Option<PathBuf> {
        if let Some(folder) = &self.shortcuts {
            return Some(folder.join(entry.id()).with_extension("lnk"));
        }
        let id = match entry {
            Entry::Desktop => FOLDERID_Desktop,
            _ => FOLDERID_Programs,
        };
        // SAFETY: Windows returns text that ends with a zero, and it is freed right here.
        let folder = unsafe {
            let text = SHGetKnownFolderPath(&raw const id, KF_FLAG_DEFAULT, None).ok()?;
            let folder = text.to_string().ok();
            windows::Win32::System::Com::CoTaskMemFree(Some(text.0.cast()));
            folder?
        };
        Some(Path::new(&folder).join("Crafter.lnk"))
    }

    /// Whether it is there and leads to this Crafter.
    pub fn is_on(&self, entry: Entry) -> bool {
        let has = |key: &str, name: &str, line: String| {
            read(&self.key(key), name).is_some_and(|(text, _)| text == line)
        };
        match entry {
            Entry::Menu => {
                has(&format!(r"{}\command", MENUS[0]), "", self.line(" \"%1\""))
                    && has(&format!(r"{}\command", MENUS[1]), "", self.line(" \"%V\""))
            }
            Entry::Path => read(&self.key("Environment"), "Path")
                .is_some_and(|(path, _)| path.split(';').any(|part| is_same(part, &self.bin()))),
            Entry::Autostart => has(RUN, "Crafter", self.line(" --tray")),
            Entry::StartMenu | Entry::Desktop => {
                self.shortcut(entry).is_some_and(|file| file.is_file())
            }
        }
    }

    pub fn set(&self, entry: Entry, on: bool) -> Result<()> {
        match entry {
            Entry::Menu => self.set_menu(on),
            Entry::Path => self.set_path(on),
            Entry::Autostart => {
                let (key, what) = (self.key(RUN), "the start with Windows");
                match on {
                    true => write(&key, "Crafter", &self.line(" --tray"), REG_SZ, what),
                    false => remove_value(&key, "Crafter", what),
                }
            }
            Entry::StartMenu | Entry::Desktop => {
                let file = self.shortcut(entry);
                let file =
                    file.ok_or_else(|| CrafterError::app("Windows names no such folder."))?;
                match on {
                    true => self.link(&file).map_err(failed("the shortcut")),
                    false if file.exists() => std::fs::remove_file(&file).map_err(|e| {
                        CrafterError::app("The shortcut was not removed.").with_source(e)
                    }),
                    false => Ok(()),
                }
            }
        }
    }

    fn set_menu(&self, on: bool) -> Result<()> {
        let what = "the right-click menu";
        for (menu, folder) in MENUS.iter().zip(["\"%1\"", "\"%V\""]) {
            let key = self.key(menu);
            if !on {
                remove_key(&key, what)?;
                continue;
            }
            write(&key, "", "Open with Crafter", REG_SZ, what)?;
            write(&key, "Icon", &self.line(""), REG_SZ, what)?;
            let line = self.line(&format!(" {folder}"));
            write(&format!(r"{key}\command"), "", &line, REG_SZ, what)?;
        }
        Ok(())
    }

    fn set_path(&self, on: bool) -> Result<()> {
        let (key, what) = (self.key("Environment"), "the PATH");
        let now = read(&key, "Path");
        if now.is_none() && is_there(&key, "Path") {
            // Never write over something that cannot be read.
            return Err(CrafterError::app(
                "Your PATH cannot be read, so it was left alone.",
            ));
        }
        if on == self.is_on(Entry::Path) {
            return Ok(());
        }
        let (path, kind) = now.unwrap_or_else(|| (String::new(), REG_EXPAND_SZ));
        match on {
            true => write(&key, "Path", &with_folder(&path, &self.bin()), kind, what)?,
            false => match without_folder(&path, &self.bin()) {
                rest if rest.is_empty() => remove_value(&key, "Path", what)?,
                rest => write(&key, "Path", &rest, kind, what)?,
            },
        }
        if self.below.is_empty() {
            // SAFETY: the text is a constant, and nothing is returned through a pointer.
            unsafe {
                SendMessageTimeoutW(
                    HWND_BROADCAST,
                    WM_SETTINGCHANGE,
                    WPARAM(0),
                    LPARAM(w!("Environment").as_ptr() as isize),
                    SMTO_ABORTIFHUNG,
                    1000,
                    None,
                )
            };
        }
        Ok(())
    }

    fn link(&self, file: &Path) -> windows::core::Result<()> {
        // SAFETY: COM is started for this thread and ended only if that worked. The objects
        // are gone before that, because they live in the inner block.
        unsafe {
            let started = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
            let made = (|| {
                let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
                link.SetPath(&HSTRING::from(self.app.as_path()))?;
                link.SetDescription(w!("Your private AI workspace"))?;
                let folder = self.app.parent().unwrap_or(Path::new(""));
                link.SetWorkingDirectory(&HSTRING::from(folder))?;
                let store: IPersistFile = link.cast()?;
                store.Save(&HSTRING::from(file), true)
            })();
            if started {
                CoUninitialize();
            }
            made
        }
    }

    /// Makes what is usually there, and corrects the rest where it leads to an old place.
    pub fn repair(&self) -> Result<()> {
        for entry in Entry::ALL {
            let usual = matches!(entry, Entry::Menu | Entry::Path | Entry::StartMenu);
            let stale = match entry {
                Entry::Autostart => is_there(&self.key(RUN), "Crafter"),
                _ => self.is_on(entry),
            };
            if usual || stale {
                self.set(entry, true)?;
            }
        }
        Ok(())
    }
}

fn is_there(key: &str, name: &str) -> bool {
    let (key, name) = (HSTRING::from(key), HSTRING::from(name));
    let any = windows::Win32::System::Registry::RRF_RT_ANY | RRF_NOEXPAND;
    // SAFETY: nothing is written anywhere.
    let code = unsafe { RegGetValueW(HKEY_CURRENT_USER, &key, &name, any, None, None, None) };
    code == ERROR_SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_as_before_after_adding_and_removing() {
        let folder = r"D:\My Apps\Crafter\bin";
        for path in [
            "",
            r"C:\a",
            r"C:\a;",
            r"C:\a;;C:\b",
            r"%USERPROFILE%\x;C:\b;;",
        ] {
            let with = with_folder(path, folder);
            assert!(with.contains(folder), "{with}");
            assert_eq!(without_folder(&with, folder), path);
            assert_eq!(without_folder(path, folder), path);
        }
        let moved = r"d:\my apps\crafter\BIN\;C:\a";
        assert_eq!(without_folder(moved, folder), r"C:\a");
    }

    #[test]
    fn entries_come_and_go() {
        let dir = tempfile::tempdir().unwrap();
        let below = format!(r"Software\Crafter-Test-{}", std::process::id());
        let mine = Integration {
            app: dir.path().join(r"a b\crafter.exe"),
            below: format!(r"{below}\"),
            shortcuts: Some(dir.path().to_owned()),
        };
        let path = format!(r"{below}\Environment");
        write(&path, "Path", r"%USERPROFILE%\bin;C:\x", REG_EXPAND_SZ, "").unwrap();
        for entry in Entry::ALL {
            assert_eq!(Entry::of(entry.id()), Some(entry));
            assert!(!mine.is_on(entry), "{entry:?}");
            mine.set(entry, true).unwrap();
            mine.set(entry, true).unwrap();
            assert!(mine.is_on(entry), "{entry:?}");
        }
        let (text, kind) = read(&path, "Path").unwrap();
        assert!(text.starts_with(r"%USERPROFILE%\bin;C:\x;"), "{text}");
        assert_eq!(kind, REG_EXPAND_SZ);
        for entry in Entry::ALL {
            mine.set(entry, false).unwrap();
            assert!(!mine.is_on(entry), "{entry:?}");
            mine.set(entry, false).unwrap();
        }
        let (text, _) = read(&path, "Path").unwrap();
        assert_eq!(text, r"%USERPROFILE%\bin;C:\x");
        mine.repair().unwrap();
        assert!(mine.is_on(Entry::Menu) && !mine.is_on(Entry::Autostart));
        remove_key(&below, "").unwrap();
    }
}
