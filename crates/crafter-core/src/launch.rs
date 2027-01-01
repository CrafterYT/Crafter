//! What the user can open from Crafter, and the keys for it (build spec, section 43).

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::{CrafterError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LaunchKind {
    App,
    Folder,
    File,
    Website,
    /// A program with its arguments. Runs in a window the user can see.
    Command,
    Playbook,
    /// Opens several other items.
    Workspace,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LaunchItem {
    /// Empty for an item that has not been saved yet.
    #[serde(default)]
    pub id: String,
    pub kind: LaunchKind,
    pub name: String,
    #[serde(default)]
    pub target: String,
    /// Where a command runs. Empty means the project folder.
    #[serde(default)]
    pub folder: String,
    /// Ask before this command runs.
    #[serde(default)]
    pub ask: bool,
    /// The items a workspace opens, in order.
    #[serde(default)]
    pub items: Vec<String>,
    #[serde(default)]
    pub keys: String,
    /// The keys work anywhere in Windows.
    #[serde(default)]
    pub global: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchCommand {
    Save(LaunchItem),
    Remove(String),
    Run(String),
    /// Shows a folder or the folder of a file in File Explorer.
    Reveal(String),
    /// Opens an address from a note in the browser.
    OpenWebsite(String),
    /// `owner` is an action or a Launch item. Empty keys take the shortcut away.
    SetKeys {
        owner: String,
        keys: String,
        global: bool,
    },
    /// `None` resets every action.
    ResetKeys(Option<String>),
    /// Makes this the project folder. It gives nobody permission to use it.
    OpenFolder(String),
    /// Keys that work anywhere were pressed.
    Pressed(String),
}

/// A key with what is held down, such as `Ctrl+Shift+L`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Shortcut {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// One upper-case character, `F1` to `F24`, or one of [`Shortcut::NAMED`].
    pub key: String,
}

impl Shortcut {
    pub const NAMED: [&str; 15] = [
        "Space",
        "Backspace",
        "Esc",
        "Enter",
        "Tab",
        "Del",
        "Ins",
        "Home",
        "End",
        "PgUp",
        "PgDn",
        "Up",
        "Down",
        "Left",
        "Right",
    ];

    /// `None` if this can never be a shortcut, for example while only Ctrl is held.
    pub fn new(ctrl: bool, alt: bool, shift: bool, key: &str) -> Option<Self> {
        let mut characters = key.chars();
        let one = match (characters.next(), characters.next()) {
            (Some(c), None) if !c.is_whitespace() && !c.is_control() => Some(c),
            _ => None,
        };
        let key = match one {
            Some(c) => c.to_uppercase().to_string(),
            None if is_function_key(key) => key.to_owned(),
            None => (*Self::NAMED.iter().find(|name| **name == key)?).to_owned(),
        };
        Some(Self {
            ctrl,
            alt,
            shift,
            key,
        })
    }

    /// Why these keys cannot be used, if so.
    pub fn problem(&self) -> Option<&'static str> {
        if !self.ctrl && !self.alt && !is_function_key(&self.key) {
            return Some("Use Ctrl or Alt with it, or a function key.");
        }
        if self.ctrl && !self.alt && !self.shift && "ACVXYZ".contains(&self.key) {
            return Some("Those keys copy, paste and undo text.");
        }
        if self.alt && !self.ctrl && matches!(self.key.as_str(), "F4" | "Tab" | "Space" | "Esc") {
            return Some("Windows uses those keys itself.");
        }
        None
    }
}

fn is_function_key(key: &str) -> bool {
    key.strip_prefix('F')
        .and_then(|number| number.parse::<u8>().ok())
        .is_some_and(|number| (1..=24).contains(&number))
}

impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (held, name) in [
            (self.ctrl, "Ctrl+"),
            (self.alt, "Alt+"),
            (self.shift, "Shift+"),
        ] {
            if held {
                f.write_str(name)?;
            }
        }
        f.write_str(&self.key)
    }
}

impl FromStr for Shortcut {
    type Err = CrafterError;

    fn from_str(text: &str) -> Result<Self> {
        let mut rest = text.trim();
        let mut held = [false; 3];
        for (held, name) in held.iter_mut().zip(["Ctrl+", "Alt+", "Shift+"]) {
            if let Some(after) = rest.strip_prefix(name) {
                (*held, rest) = (true, after);
            }
        }
        let [ctrl, alt, shift] = held;
        Self::new(ctrl, alt, shift, rest)
            .ok_or_else(|| CrafterError::app(format!("\"{text}\" is not a shortcut.")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_read_back_as_written() {
        for text in [
            "Ctrl+K",
            "Ctrl+Alt+Space",
            "Ctrl+Shift+Backspace",
            "Ctrl+,",
            "Ctrl++",
            "F5",
            "Alt+Right",
        ] {
            assert_eq!(text.parse::<Shortcut>().unwrap().to_string(), text);
        }
        assert_eq!("Ctrl+k".parse::<Shortcut>().unwrap().to_string(), "Ctrl+K");
        for bad in ["", "Ctrl+", "Ctrl+Foo", "F25", "Hyper+K"] {
            assert!(bad.parse::<Shortcut>().is_err(), "{bad}");
        }
    }

    #[test]
    fn keys_for_writing_are_refused() {
        for bad in ["K", "Shift+K", "Ctrl+C", "Ctrl+Z", "Alt+F4", "Enter"] {
            assert!(
                bad.parse::<Shortcut>().unwrap().problem().is_some(),
                "{bad}"
            );
        }
        for good in ["Ctrl+K", "Ctrl+Shift+C", "F5", "Alt+1"] {
            assert_eq!(good.parse::<Shortcut>().unwrap().problem(), None, "{good}");
        }
    }
}
