//! Asks Windows which program is in front and since when the user is away.

use std::time::Duration;

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
use windows::core::PWSTR;

pub struct Seen {
    /// The file name of the program in front. `None` on the lock screen.
    pub program: Option<String>,
    pub idle: Duration,
}

/// One look. It never asks for the title of a window.
pub fn look() -> Seen {
    let program = program().filter(|name| !name.eq_ignore_ascii_case("LockApp.exe"));
    Seen {
        program,
        idle: idle(),
    }
}

#[allow(unsafe_code)]
fn idle() -> Duration {
    let mut last = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: the structure is ours and knows its size.
    let (known, now) = unsafe { (GetLastInputInfo(&mut last), GetTickCount()) };
    if !known.as_bool() {
        return Duration::ZERO;
    }
    // The counter begins again after 49 days.
    Duration::from_millis(now.wrapping_sub(last.dwTime).into())
}

#[allow(unsafe_code)]
fn program() -> Option<String> {
    let mut process = 0;
    // SAFETY: only plain values go in and out.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut process)) };
    if process == 0 {
        return None;
    }
    let mut name = [0_u16; 1024];
    let mut length = name.len() as u32;
    // SAFETY: the handle is closed before anything else happens, and `length` says how much
    // room `name` has.
    let read = unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process).ok()?;
        let read = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(name.as_mut_ptr()),
            &mut length,
        );
        let _ = CloseHandle(handle);
        read
    };
    read.ok()?;
    let path = String::from_utf16_lossy(&name[..length as usize]);
    path.rsplit('\\').next().map(str::to_owned)
}
