use std::path::{Path, PathBuf};

use crafter_core::terminal::ShellKind;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
use windows::core::w;

/// A program for a tab, with its full path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub path: PathBuf,
    pub args: Vec<String>,
}

/// Where a shell is, if this PC has it. Claude Code is found by its own adapter.
pub fn find(kind: ShellKind) -> Option<Program> {
    let under =
        |variable: &str, rest: &str| Some(Path::new(&std::env::var_os(variable)?).join(rest));
    let (places, args): (Vec<Option<PathBuf>>, &[&str]) = match kind {
        ShellKind::Powershell => (
            vec![
                under("PROGRAMFILES", r"PowerShell\7\pwsh.exe"),
                under(
                    "SYSTEMROOT",
                    r"System32\WindowsPowerShell\v1.0\powershell.exe",
                ),
            ],
            &["-NoLogo"],
        ),
        ShellKind::Cmd => (vec![under("SYSTEMROOT", r"System32\cmd.exe")], &[]),
        ShellKind::GitBash => (
            vec![
                under("PROGRAMFILES", r"Git\bin\bash.exe"),
                under("LOCALAPPDATA", r"Programs\Git\bin\bash.exe"),
                git_from_path(),
            ],
            &["--login", "-i"],
        ),
        // wsl.exe is part of Windows, also when there is no Linux to start.
        ShellKind::Wsl if !has_linux() => return None,
        ShellKind::Wsl => (vec![under("SYSTEMROOT", r"System32\wsl.exe")], &[]),
        ShellKind::ClaudeCode => return None,
    };
    let path = places.into_iter().flatten().find(|path| path.is_file())?;
    let args = args.iter().map(|arg| (*arg).to_owned()).collect();
    Some(Program { path, args })
}

/// Git's own folder, from `git.exe` in `cmd` or `bin`.
fn git_from_path() -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .filter(|folder| folder.join("git.exe").is_file())
        .find_map(|folder| Some(folder.parent()?.join(r"bin\bash.exe")))
}

#[allow(unsafe_code)]
fn has_linux() -> bool {
    // SAFETY: fixed names, and no buffer: this only asks whether the value is there.
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Lxss"),
            w!("DefaultDistribution"),
            RRF_RT_REG_SZ,
            None,
            None,
            None,
        )
    };
    result.is_ok()
}
