//! Turns what Slint reports for a key press into a shortcut.

use crafter_core::launch::Shortcut;
use slint::SharedString;
use slint::platform::Key;

const NAMES: [(Key, &str); 39] = [
    (Key::Backspace, "Backspace"),
    (Key::Escape, "Esc"),
    (Key::Return, "Enter"),
    (Key::Tab, "Tab"),
    // Tab while Shift is held.
    (Key::Backtab, "Tab"),
    (Key::Delete, "Del"),
    (Key::Insert, "Ins"),
    (Key::Home, "Home"),
    (Key::End, "End"),
    (Key::PageUp, "PgUp"),
    (Key::PageDown, "PgDn"),
    (Key::UpArrow, "Up"),
    (Key::DownArrow, "Down"),
    (Key::LeftArrow, "Left"),
    (Key::RightArrow, "Right"),
    (Key::F1, "F1"),
    (Key::F2, "F2"),
    (Key::F3, "F3"),
    (Key::F4, "F4"),
    (Key::F5, "F5"),
    (Key::F6, "F6"),
    (Key::F7, "F7"),
    (Key::F8, "F8"),
    (Key::F9, "F9"),
    (Key::F10, "F10"),
    (Key::F11, "F11"),
    (Key::F12, "F12"),
    (Key::F13, "F13"),
    (Key::F14, "F14"),
    (Key::F15, "F15"),
    (Key::F16, "F16"),
    (Key::F17, "F17"),
    (Key::F18, "F18"),
    (Key::F19, "F19"),
    (Key::F20, "F20"),
    (Key::F21, "F21"),
    (Key::F22, "F22"),
    (Key::F23, "F23"),
    (Key::F24, "F24"),
];

/// `None` while only Ctrl, Alt or Shift is held.
pub fn shortcut(text: &str, ctrl: bool, alt: bool, shift: bool) -> Option<Shortcut> {
    if text == " " {
        return Shortcut::new(ctrl, alt, shift, "Space");
    }
    let named = NAMES
        .iter()
        .find(|(key, _)| SharedString::from(*key) == text);
    match named {
        Some((_, name)) => Shortcut::new(ctrl, alt, shift, name),
        // The other special keys have characters of their own, which nobody can type.
        None if text.chars().all(|c| !matches!(c, '\u{e000}'..='\u{f8ff}')) => {
            Shortcut::new(ctrl, alt, shift, text)
        }
        None => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_get_the_names_of_the_settings() {
        let read = |key: SharedString| shortcut(&key, true, false, true).map(|s| s.to_string());
        for (key, name) in [
            ("l".into(), "Ctrl+Shift+L"),
            (" ".into(), "Ctrl+Shift+Space"),
            (Key::Backspace.into(), "Ctrl+Shift+Backspace"),
            (Key::F12.into(), "Ctrl+Shift+F12"),
            (Key::Backtab.into(), "Ctrl+Shift+Tab"),
        ] {
            assert_eq!(read(key).unwrap(), name);
        }
        for held in [Key::Control, Key::Shift, Key::Alt, Key::Meta, Key::CapsLock] {
            assert_eq!(read(held.into()), None);
        }
    }
}
