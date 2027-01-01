#![allow(unsafe_code)] // Windows lists its windows through a callback.

use crafter_core::{CrafterError, Result};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GetForegroundWindow, GetWindow, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, PostMessageW, SW_RESTORE,
    SetForegroundWindow, ShowWindow, WM_CLOSE,
};
use windows::core::{BOOL, PWSTR};

use crate::failed;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    pub id: isize,
    /// The file name of its program, without `.exe`.
    pub app: String,
    pub title: String,
}

pub(crate) fn handle(id: isize) -> HWND {
    HWND(id as *mut _)
}

fn process_of(window: HWND) -> u32 {
    let mut process = 0;
    // SAFETY: only plain values go in and out.
    unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
    process
}

fn program(process: u32) -> Option<String> {
    let mut name = [0_u16; 1024];
    let mut length = name.len() as u32;
    // SAFETY: the handle is closed before anything else happens, and `length` says how much
    // room `name` has.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process).ok()?;
        let read = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(name.as_mut_ptr()),
            &mut length,
        );
        let _ = CloseHandle(handle);
        read.ok()?;
    }
    let path = String::from_utf16_lossy(name.get(..length as usize)?);
    let name = path.rsplit('\\').next()?;
    let end = name.len().saturating_sub(4);
    Some(match name.get(end..) {
        Some(kind) if kind.eq_ignore_ascii_case(".exe") => name.get(..end)?.to_owned(),
        _ => name.to_owned(),
    })
}

fn describe(window: HWND) -> Option<Window> {
    let process = process_of(window);
    // Crafter's own cards are answered by the user alone.
    if process == 0 || process == std::process::id() && !cfg!(test) {
        return None;
    }
    let mut title = [0_u16; 512];
    // SAFETY: the buffer is ours.
    let length = unsafe { GetWindowTextW(window, &mut title) };
    let title = String::from_utf16_lossy(title.get(..usize::try_from(length).ok()?)?);
    Some(Window {
        id: window.0 as isize,
        app: program(process)?,
        title,
    })
}

/// The normal windows, the front one first. Never the ones of Crafter.
pub fn windows() -> Vec<Window> {
    unsafe extern "system" fn look(window: HWND, found: LPARAM) -> BOOL {
        // SAFETY: this is the vector below, and nobody else uses it during the call. The
        // handle is valid while Windows calls.
        unsafe {
            let found = &mut *(found.0 as *mut Vec<Window>);
            if IsWindowVisible(window).as_bool()
                && GetWindow(window, GW_OWNER).is_err()
                && let Some(one) = describe(window)
                && !one.title.is_empty()
            {
                found.push(one);
            }
        }
        true.into()
    }
    let mut found: Vec<Window> = Vec::new();
    // SAFETY: `look` is only called until EnumWindows returns.
    let _ = unsafe { EnumWindows(Some(look), LPARAM(&raw mut found as isize)) };
    found
}

/// The window, if it is still there and not one of Crafter.
pub(crate) fn existing(id: isize) -> Result<Window> {
    // SAFETY: any number may be asked for.
    let exists = unsafe { IsWindow(Some(handle(id))) }.as_bool();
    let found = exists.then(|| describe(handle(id))).flatten();
    found.ok_or_else(|| CrafterError::app("There is no such window. List the windows again."))
}

pub fn focus(id: isize) -> Result<Window> {
    let window = existing(id)?;
    // SAFETY: a window that has gone in between only makes these fail.
    unsafe {
        if IsIconic(handle(id)).as_bool() {
            let _ = ShowWindow(handle(id), SW_RESTORE);
        }
        let _ = SetForegroundWindow(handle(id));
    }
    is_front(id)?;
    Ok(window)
}

/// Keys and the mouse go to whatever is in front, so that has to be the right window.
pub(crate) fn is_front(id: isize) -> Result<()> {
    for _ in 0..10 {
        // SAFETY: takes nothing.
        if unsafe { GetForegroundWindow() } == handle(id) {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    Err(CrafterError::app(
        "Windows did not bring this window to the front.",
    ))
}

/// Asks it to close, as its own X does. It can still ask about unsaved work.
pub fn close(id: isize) -> Result<()> {
    existing(id)?;
    // SAFETY: only plain values go in.
    unsafe { PostMessageW(Some(handle(id)), WM_CLOSE, WPARAM(0), LPARAM(0)) }
        .map_err(failed("This window cannot be closed."))
}
