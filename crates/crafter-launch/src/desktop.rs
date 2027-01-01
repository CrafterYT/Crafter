//! Opens things in Windows.

#![allow(unsafe_code)] // Programs, files and addresses are opened by Windows itself.

use std::path::{Path, PathBuf};

use crafter_core::launch::{LaunchItem, LaunchKind, Shortcut};
use crafter_core::{CrafterError, Result};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GetWindow, GetWindowTextLengthW, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, SW_RESTORE, SW_SHOWNORMAL, SetForegroundWindow, ShowWindow,
};
use windows::core::{BOOL, HSTRING, PWSTR, w};

/// What Crafter asks of Windows. Tests use a pretend one.
pub trait Desktop: Send + Sync {
    /// Brings an app that is already open to the front. `false` if it is not open.
    fn focus(&self, item: &LaunchItem) -> bool;
    fn open(&self, item: &LaunchItem) -> Result<()>;
    fn reveal(&self, path: &str) -> Result<()>;
    /// Makes keys work anywhere, or takes them away. Fails if another app has them.
    fn set_hotkey(&self, owner: &str, keys: Option<&Shortcut>) -> Result<()>;
}

/// Runs a program in a terminal tab.
type RunCommand = dyn Fn(&LaunchItem, PathBuf, Vec<String>) -> Result<()> + Send + Sync;
type SetHotkey = dyn Fn(&str, Option<&Shortcut>) -> Result<()> + Send + Sync;

pub struct WindowsDesktop {
    pub run: Box<RunCommand>,
    pub set_hotkey: Box<SetHotkey>,
}

impl WindowsDesktop {
    /// Never through a shell.
    fn run_command(&self, item: &LaunchItem) -> Result<()> {
        let mut words = split_words(&item.target).into_iter();
        let name = words.next().unwrap_or_default();
        let program = find_program(&name)
            .ok_or_else(|| CrafterError::app(format!("There is no program named \"{name}\".")))?;
        (self.run)(item, program, words.collect())
    }
}

impl Desktop for WindowsDesktop {
    fn focus(&self, item: &LaunchItem) -> bool {
        if item.kind != LaunchKind::App {
            return false;
        }
        let (program, _) = split(&item.target);
        let Some(window) = window_of(Path::new(&program)) else {
            return false;
        };
        // SAFETY: These take any window handle, also one that has just closed.
        unsafe {
            if IsIconic(window).as_bool() {
                let _ = ShowWindow(window, SW_RESTORE);
            }
            SetForegroundWindow(window).as_bool()
        }
    }

    fn open(&self, item: &LaunchItem) -> Result<()> {
        match item.kind {
            LaunchKind::App => {
                let (program, arguments) = split(&item.target);
                shell_open(&program, arguments)
            }
            LaunchKind::Folder | LaunchKind::File | LaunchKind::Website => {
                shell_open(&item.target, "")
            }
            LaunchKind::Command => self.run_command(item),
            LaunchKind::Playbook => Err(CrafterError::app("Playbooks come in a later version.")),
            LaunchKind::Workspace => Err(CrafterError::app(
                "A workspace cannot be inside another one.",
            )),
        }
    }

    fn reveal(&self, path: &str) -> Result<()> {
        let mut path = Path::new(path);
        if !path.is_dir() {
            path = path.parent().unwrap_or(path);
        }
        shell_open(&path.to_string_lossy(), "")
    }

    fn set_hotkey(&self, owner: &str, keys: Option<&Shortcut>) -> Result<()> {
        (self.set_hotkey)(owner, keys)
    }
}

/// Opens a file, program or address the way a double click does. If it needs an
/// administrator, Windows asks the user itself.
fn shell_open(target: &str, arguments: &str) -> Result<()> {
    let folder = Path::new(target).parent().filter(|f| f.is_dir());
    let folder = folder.map(|f| HSTRING::from(f.as_os_str()));
    // SAFETY: The texts live until the call returns.
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(target),
            &HSTRING::from(arguments),
            &folder.unwrap_or_default(),
            SW_SHOWNORMAL,
        )
    };
    // The numbers are documented with ShellExecuteW; above 32 means it worked.
    match result.0 as usize {
        33.. => Ok(()),
        2 | 3 => Err(CrafterError::app(format!("{target} was not found."))),
        5 => Err(CrafterError::app(format!(
            "Windows did not allow {target}."
        ))),
        31 => Err(CrafterError::app(format!(
            "No app is set to open {target}."
        ))),
        code => Err(CrafterError::app(format!(
            "Windows could not open {target} (code {code})."
        ))),
    }
}

/// Looks in the folders of PATH, like a terminal does, but not in the current folder:
/// a project must not be able to replace a program.
fn find_program(name: &str) -> Option<PathBuf> {
    let endings: &[&str] = if Path::new(name).extension().is_some() {
        &[""]
    } else {
        &[".exe", ".cmd", ".bat"]
    };
    let with_ending = |folder: &Path| {
        endings
            .iter()
            .map(|ending| folder.join(format!("{name}{ending}")))
            .find(|path| path.is_file())
    };
    if Path::new(name).is_absolute() {
        return with_ending(Path::new(""));
    }
    if name.contains(['\\', '/', ':']) {
        return None;
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .filter(|folder| folder.is_absolute())
        .find_map(|folder| with_ending(&folder))
}

/// The program and the rest of a line such as `"C:\My app\app.exe" --new`. A path with
/// spaces needs no quotes if it exists.
fn split(target: &str) -> (String, &str) {
    let target = target.trim();
    if Path::new(target).is_file() {
        return (target.to_owned(), "");
    }
    if let Some((program, rest)) = target.strip_prefix('"').and_then(|t| t.split_once('"')) {
        return (program.to_owned(), rest.trim_start());
    }
    // The longest beginning that is a file.
    let spaces = target.rmatch_indices(' ').map(|(at, _)| at);
    for at in spaces {
        if Path::new(&target[..at]).is_file() {
            return (target[..at].to_owned(), target[at..].trim_start());
        }
    }
    match target.split_once(' ') {
        Some((program, rest)) if !Path::new(target).is_absolute() => (program.to_owned(), rest),
        _ => (target.to_owned(), ""),
    }
}

/// Words separated by spaces; quotes keep one together.
pub fn split_words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quoted = false;
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                word.get_or_insert_default();
            }
            c if c.is_whitespace() && !quoted => words.extend(word.take()),
            c => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    words
}

/// The first normal window of this program.
fn window_of(program: &Path) -> Option<HWND> {
    struct Search<'a> {
        program: &'a Path,
        found: Option<HWND>,
    }
    unsafe extern "system" fn look(window: HWND, search: LPARAM) -> BOOL {
        // SAFETY: `search` is the pointer given to EnumWindows below, which is still running.
        let search = unsafe { &mut *(search.0 as *mut Search) };
        // SAFETY: Windows gives a handle that is valid during this call.
        let normal = unsafe {
            IsWindowVisible(window).as_bool()
                && GetWindowTextLengthW(window) > 0
                && GetWindow(window, GW_OWNER).is_err()
        };
        if normal && program_of(window).is_some_and(|path| same_file(&path, search.program)) {
            search.found = Some(window);
        }
        search.found.is_none().into()
    }
    let mut search = Search {
        program,
        found: None,
    };
    // SAFETY: `search` outlives the call. Stopping early is reported as an error.
    let _ = unsafe { EnumWindows(Some(look), LPARAM(&raw mut search as isize)) };
    search.found
}

fn same_file(a: &Path, b: &Path) -> bool {
    a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
}

fn program_of(window: HWND) -> Option<PathBuf> {
    let mut id = 0;
    let mut buffer = [0; 1024];
    let mut length = buffer.len() as u32;
    // SAFETY: The process handle is closed again, and Windows writes no more than `length`
    // characters.
    unsafe {
        GetWindowThreadProcessId(window, Some(&mut id));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id).ok()?;
        let text = PWSTR(buffer.as_mut_ptr());
        let asked = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, text, &mut length);
        let _ = CloseHandle(process);
        asked.ok()?;
    }
    Some(String::from_utf16_lossy(&buffer[..length as usize]).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_becomes_a_program_and_its_words() {
        assert_eq!(
            split_words(r#"git commit -m "two words" "" x"#),
            ["git", "commit", "-m", "two words", "", "x"]
        );
        assert_eq!(
            split(r#""C:\A b\c.exe" --new"#),
            (r"C:\A b\c.exe".into(), "--new")
        );
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join("my app.exe");
        std::fs::write(&program, "").unwrap();
        let text = program.to_str().unwrap();
        assert_eq!(split(text), (text.into(), ""));
        assert_eq!(split(&format!("{text} -a b")), (text.into(), "-a b"));
    }

    #[test]
    fn programs_are_found_in_path_only() {
        assert!(find_program("cmd").unwrap().is_absolute());
        for bad in ["no-such-program-here", r".\cmd", "..\\cmd.exe", "C:cmd"] {
            assert_eq!(find_program(bad), None, "{bad}");
        }
    }
}
