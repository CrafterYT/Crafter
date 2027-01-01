//! Real keys and mouse clicks. Callers check first that the right window is in front.

#![allow(unsafe_code)] // SendInput takes plain structures.

use crafter_core::{CrafterError, Result};
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, MOUSE_EVENT_FLAGS, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT,
    SendInput, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::SetCursorPos;

use crate::failed;
use crate::windows_list::{focus, is_front};

fn send(inputs: &[INPUT]) -> Result<()> {
    // SAFETY: the structures are ours and of the size that is given.
    let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
    match sent as usize == inputs.len() {
        true => Ok(()),
        false => Err(CrafterError::app("Windows did not take the input.")),
    }
}

fn key(code: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(code),
                wScan: scan,
                dwFlags: flags,
                ..KEYBDINPUT::default()
            },
        },
    }
}

fn mouse(flags: MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: flags,
                ..MOUSEINPUT::default()
            },
        },
    }
}

pub(crate) fn click(x: i32, y: i32) -> Result<()> {
    // SAFETY: only plain values go in.
    unsafe { SetCursorPos(x, y) }.map_err(failed("The mouse could not be moved."))?;
    send(&[mouse(MOUSEEVENTF_LEFTDOWN), mouse(MOUSEEVENTF_LEFTUP)])
}

pub(crate) fn text(text: &str) -> Result<()> {
    let units = text.encode_utf16();
    let inputs: Vec<_> = units
        .flat_map(|unit| {
            [
                key(0, unit, KEYEVENTF_UNICODE),
                key(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP),
            ]
        })
        .collect();
    send(&inputs)
}

/// Types into the window in front. A new line is made with Shift+Enter, because Enter sends.
pub(crate) fn lines(id: isize, all: &str) -> Result<()> {
    for (index, line) in all.lines().enumerate() {
        if index > 0 {
            keys(id, "Shift+Enter")?;
        }
        let clean = |c: char| if c.is_control() { ' ' } else { c };
        let line: Vec<_> = line.chars().map(clean).collect();
        for part in line.chunks(200) {
            // The user may have gone to another window in between.
            is_front(id)?;
            text(&part.iter().collect::<String>())?;
        }
    }
    Ok(())
}

/// The codes of a combination such as `Ctrl+Shift+S`, or `None`.
pub(crate) fn codes(keys: &str) -> Option<Vec<u16>> {
    let code = |name: &str| -> Option<u16> {
        let name = name.trim().to_ascii_lowercase();
        Some(match name.as_str() {
            "ctrl" => 0x11,
            "shift" => 0x10,
            "alt" => 0x12,
            "win" => 0x5B,
            "enter" => 0x0D,
            "tab" => 0x09,
            "esc" | "escape" => 0x1B,
            "space" => 0x20,
            "backspace" => 0x08,
            "delete" => 0x2E,
            "insert" => 0x2D,
            "home" => 0x24,
            "end" => 0x23,
            "pageup" => 0x21,
            "pagedown" => 0x22,
            "left" => 0x25,
            "up" => 0x26,
            "right" => 0x27,
            "down" => 0x28,
            _ => {
                let mut chars = name.chars();
                match (chars.next()?, chars.as_str()) {
                    (c, "") if c.is_ascii_alphanumeric() => c.to_ascii_uppercase() as u16,
                    ('f', number) => {
                        let number: u16 = number.parse().ok()?;
                        (1..=12).contains(&number).then_some(0x6F + number)?
                    }
                    _ => return None,
                }
            }
        })
    };
    keys.split('+').map(code).collect()
}

/// Presses a combination in this window.
pub fn keys(id: isize, keys: &str) -> Result<()> {
    let codes = codes(keys)
        .ok_or_else(|| CrafterError::app("Write keys like Ctrl+S, Tab, F5 or PageDown."))?;
    focus(id)?;
    let down = codes.iter().map(|&code| key(code, 0, KEYBD_EVENT_FLAGS(0)));
    let up = codes
        .iter()
        .rev()
        .map(|&code| key(code, 0, KEYEVENTF_KEYUP));
    send(&down.chain(up).collect::<Vec<_>>())
}

pub fn lock() -> Result<()> {
    // SAFETY: takes nothing.
    unsafe { LockWorkStation() }.map_err(failed("Windows did not lock."))
}

/// `restart` or `shutdown`, with half a minute to change one's mind.
pub fn power(action: &str) -> Result<()> {
    let flag = match action {
        "restart" => "/r",
        "shutdown" => "/s",
        _ => return Err(CrafterError::app("Actions: lock, restart, shutdown.")),
    };
    let done = std::process::Command::new("shutdown.exe")
        .args([flag, "/t", "30"])
        .status();
    match done.is_ok_and(|status| status.success()) {
        true => Ok(()),
        false => Err(CrafterError::app("Windows refused this.")),
    }
}
