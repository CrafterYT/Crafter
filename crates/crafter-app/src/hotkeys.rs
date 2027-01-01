//! Shortcuts that work anywhere in Windows. They belong to a thread that waits for them.

#![allow(unsafe_code)] // Windows delivers these shortcuts as thread messages only.

use std::collections::HashMap;
use std::sync::mpsc;

use crafter_core::launch::Shortcut;
use crafter_core::{CrafterError, Result};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey,
    UnregisterHotKey, VkKeyScanW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, WM_APP, WM_HOTKEY,
};

struct Request {
    owner: String,
    keys: Option<Shortcut>,
    done: mpsc::SyncSender<bool>,
}

/// The thread ends with the process, and Windows then frees the shortcuts.
pub(crate) struct Hotkeys {
    thread: u32,
    requests: mpsc::Sender<Request>,
}

impl Hotkeys {
    /// `pressed` receives the owner of the shortcut.
    pub(crate) fn start(pressed: impl Fn(String) + Send + 'static) -> Result<Self> {
        let failed = || CrafterError::app("Crafter could not start its shortcuts.");
        let (requests, receiver) = mpsc::channel();
        let (ready, started) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("crafter-hotkeys".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let mut message = MSG::default();
                // SAFETY: `message` outlives the call, which gives this thread a message queue,
                // so that nothing sent to it from now on is lost.
                let thread = unsafe {
                    let _ = PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE);
                    GetCurrentThreadId()
                };
                if ready.send(thread).is_ok() {
                    wait(&receiver, &pressed);
                }
            })
            .map_err(|e| failed().with_source(e))?;
        let thread = started.recv().map_err(|e| failed().with_source(e))?;
        Ok(Self { thread, requests })
    }

    /// Gives the owner these keys instead of the ones before. `None` takes them away.
    pub(crate) fn set(&self, owner: &str, keys: Option<&Shortcut>) -> Result<()> {
        if let Some(keys) = keys.filter(|keys| code(keys).is_none()) {
            return Err(CrafterError::app(format!(
                "{keys} cannot work outside Crafter. Use a letter, a digit or a function key."
            )));
        }
        let (done, answer) = mpsc::sync_channel(1);
        let request = Request {
            owner: owner.to_owned(),
            keys: keys.cloned(),
            done,
        };
        let sent = self.requests.send(request).is_ok();
        // SAFETY: This only posts a number to the thread.
        let woken = unsafe { PostThreadMessageW(self.thread, WM_APP, WPARAM(0), LPARAM(0)) };
        if !sent || woken.is_err() {
            return Err(CrafterError::app(
                "Shortcuts outside Crafter stopped working.",
            ));
        }
        match (answer.recv(), keys) {
            (Ok(false), Some(keys)) => Err(CrafterError::app(format!(
                "Another app already uses {keys}."
            ))),
            _ => Ok(()),
        }
    }
}

fn wait(requests: &mpsc::Receiver<Request>, pressed: &impl Fn(String)) {
    let mut owners: HashMap<i32, String> = HashMap::new();
    let mut next = 0;
    let mut message = MSG::default();
    // SAFETY: `message` outlives each call. 0 means quit and -1 a failure.
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        if message.message == WM_HOTKEY {
            if let Some(owner) = owners.get(&(message.wParam.0 as i32)) {
                pressed(owner.clone());
            }
            continue;
        }
        while let Ok(Request { owner, keys, done }) = requests.try_recv() {
            owners.retain(|id, other| {
                if *other == owner {
                    // SAFETY: The id was registered by this thread.
                    let _ = unsafe { UnregisterHotKey(None, *id) };
                }
                *other != owner
            });
            let works = match keys.as_ref().and_then(code) {
                Some((held, key)) => {
                    next += 1;
                    // SAFETY: The shortcut belongs to this thread and has a new id.
                    let works = unsafe { RegisterHotKey(None, next, held, key) }.is_ok();
                    if works {
                        owners.insert(next, owner);
                    }
                    works
                }
                None => true,
            };
            let _ = done.send(works);
        }
    }
}

/// What Windows calls these keys.
fn code(keys: &Shortcut) -> Option<(HOT_KEY_MODIFIERS, u32)> {
    let mut held = MOD_NOREPEAT;
    for (is_held, name) in [
        (keys.ctrl, MOD_CONTROL),
        (keys.alt, MOD_ALT),
        (keys.shift, MOD_SHIFT),
    ] {
        if is_held {
            held |= name;
        }
    }
    let key = match keys.key.as_str() {
        "Backspace" => 0x08,
        "Tab" => 0x09,
        "Enter" => 0x0d,
        "Esc" => 0x1b,
        "Space" => 0x20,
        "PgUp" => 0x21,
        "PgDn" => 0x22,
        "End" => 0x23,
        "Home" => 0x24,
        "Left" => 0x25,
        "Up" => 0x26,
        "Right" => 0x27,
        "Down" => 0x28,
        "Ins" => 0x2d,
        "Del" => 0x2e,
        key => {
            let mut letters = key.encode_utf16();
            match (letters.next()?, letters.next()) {
                (letter, None) => {
                    let lower = char::from_u32(letter.into())?.to_lowercase().next()?;
                    // SAFETY: A plain question about the keyboard layout.
                    let scan = unsafe { VkKeyScanW(u16::try_from(u32::from(lower)).ok()?) };
                    // The upper byte tells which keys must be held to type it. -1: no key.
                    u32::try_from(scan).ok().filter(|scan| *scan < 0x100)?
                }
                // F1 to F24.
                _ => 0x6f + key.strip_prefix('F')?.parse::<u32>().ok()?,
            }
        }
    };
    Some((held, key))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_have_the_codes_of_windows() {
        let code = |text: &str| code(&text.parse().unwrap()).map(|(_, key)| key);
        assert_eq!(code("Ctrl+Alt+K"), Some(0x4b));
        assert_eq!(code("Ctrl+Alt+Space"), Some(0x20));
        assert_eq!(code("Ctrl+Alt+F1"), Some(0x70));
        assert_eq!(code("Ctrl+Alt+F24"), Some(0x87));
        assert_eq!(code("Ctrl+Alt+数"), None);
    }

    #[test]
    fn taken_keys_are_refused_until_they_are_free() {
        // Keys nobody uses, so the test does not disturb the PC.
        let keys = "Ctrl+Alt+Shift+F23".parse().unwrap();
        let ours = Hotkeys::start(|_| {}).unwrap();
        let theirs = Hotkeys::start(|_| {}).unwrap();
        theirs.set("other", Some(&keys)).unwrap();
        let error = ours.set("mine", Some(&keys)).unwrap_err();
        assert_eq!(
            error.to_string(),
            "Another app already uses Ctrl+Alt+Shift+F23."
        );
        theirs.set("other", None).unwrap();
        ours.set("mine", Some(&keys)).unwrap();
        assert!(theirs.set("other", Some(&keys)).is_err());
    }
}
