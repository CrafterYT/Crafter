//! What the Hand may do by itself, what waits for a yes, and what it never does.

use crafter_core::money;

use crate::Control;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rule {
    Go,
    /// Waits for the user.
    Hold,
    Never(&'static str),
}

/// Programs that run whatever is typed into them. Each input is shown first.
const SHELLS: [&str; 16] = [
    "cmd",
    "powershell",
    "powershell_ise",
    "pwsh",
    "windowsterminal",
    "conhost",
    "openconsole",
    "bash",
    "mintty",
    "wsl",
    "putty",
    "code",
    "cursor",
    "windsurf",
    "devenv",
    "claude",
];
/// Settings of the whole PC.
const SYSTEM: [&str; 7] = [
    "systemsettings",
    "control",
    "mmc",
    "taskmgr",
    "msiexec",
    "services",
    "explorer",
];
const NEVER: [&str; 12] = [
    "regedit",
    "consent",
    "credentialuibroker",
    "securityhealthsystray",
    "sechealthui",
    "keepass",
    "keepassxc",
    "1password",
    "bitwarden",
    "lastpass",
    "dashlane",
    "logonui",
];
const NO: &str = "The Hand stays out of passwords, security and the registry.";

fn is_in(list: &[&str], app: &str) -> bool {
    let app = app.to_lowercase();
    list.contains(&app.as_str())
}

pub fn is_risky(text: &str, words: &[String]) -> bool {
    let text = text.to_lowercase();
    words.iter().any(|word| text.contains(&word.to_lowercase()))
}

/// For reading as well.
pub fn window(app: &str) -> Rule {
    match is_in(&NEVER, app) {
        true => Rule::Never(NO),
        false => Rule::Go,
    }
}

pub fn click(app: &str, control: &Control, words: &[String]) -> Rule {
    if is_in(&NEVER, app) {
        Rule::Never(NO)
    } else if money::pays(&control.name) {
        Rule::Never(money::NO)
    } else if control.name.trim().is_empty()
        || is_risky(&control.name, words)
        || is_in(&SHELLS, app)
        || is_in(&SYSTEM, app)
    {
        // Nobody can tell what a button without a name does.
        Rule::Hold
    } else {
        Rule::Go
    }
}

pub fn typing(app: &str, control: &Control, text: &str) -> Rule {
    if control.password {
        return Rule::Never("Passwords are typed by the user, never by the Hand.");
    }
    if is_in(&NEVER, app) {
        return Rule::Never(NO);
    }
    if money::has_card_number(text) {
        return Rule::Never(money::NO);
    }
    // A line break can send a message.
    match is_in(&SHELLS, app) || is_in(&SYSTEM, app) || text.contains(['\n', '\r']) {
        true => Rule::Hold,
        false => Rule::Go,
    }
}

const HARMLESS_KEYS: [&str; 30] = [
    "tab",
    "shift+tab",
    "esc",
    "escape",
    "left",
    "right",
    "up",
    "down",
    "home",
    "end",
    "pageup",
    "pagedown",
    "f5",
    "ctrl+a",
    "ctrl+c",
    "ctrl+f",
    "ctrl+z",
    "ctrl+y",
    "ctrl+s",
    "ctrl+n",
    "ctrl+t",
    "ctrl+l",
    "ctrl+tab",
    "ctrl+home",
    "ctrl+end",
    "shift+left",
    "shift+right",
    "ctrl+left",
    "ctrl+right",
    "backspace",
];

pub fn keys(app: &str, keys: &str) -> Rule {
    let keys = keys.to_lowercase().replace(' ', "");
    if is_in(&NEVER, app) {
        Rule::Never(NO)
    } else if HARMLESS_KEYS.contains(&keys.as_str()) && !is_in(&SHELLS, app) {
        Rule::Go
    } else {
        Rule::Hold
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn control(name: &str, password: bool) -> Control {
        Control {
            name: name.into(),
            role: "button",
            enabled: true,
            password,
            area: (0, 0, 1, 1),
        }
    }

    #[test]
    fn risky_things_wait_and_passwords_never_happen() {
        let words = ["send".to_owned(), "delete".to_owned()];
        let click = |app: &str, name: &str| click(app, &control(name, false), &words);
        assert_eq!(click("notepad", "File"), Rule::Go);
        assert_eq!(click("outlook", "Send now"), Rule::Hold);
        assert_eq!(click("notepad", " "), Rule::Hold);
        assert_eq!(click("SystemSettings", "Privacy"), Rule::Hold);
        assert!(matches!(click("consent", "Yes"), Rule::Never(_)));
        assert_eq!(click("shop", "Buy now"), Rule::Never(money::NO));
        let typing = |app: &str, password, text: &str| typing(app, &control("x", password), text);
        assert_eq!(typing("notepad", false, "Hello"), Rule::Go);
        assert_eq!(typing("slack", false, "Hello\n"), Rule::Hold);
        let card = typing("shop", false, "4242 4242 4242 4242");
        assert_eq!(card, Rule::Never(money::NO));
        assert_eq!(typing("WindowsTerminal", false, "dir"), Rule::Hold);
        assert!(matches!(typing("notepad", true, "x"), Rule::Never(_)));
        assert_eq!(keys("notepad", "Ctrl+S"), Rule::Go);
        for risky in [
            "Alt+F4",
            "Shift+Delete",
            "Ctrl+Shift+Esc",
            "Win+R",
            "Enter",
            "Ctrl+V",
        ] {
            assert_eq!(keys("notepad", risky), Rule::Hold, "{risky}");
        }
        assert_eq!(keys("cmd", "Ctrl+C"), Rule::Hold);
        for keys in ["Ctrl+Shift+S", "F12", "pagedown"] {
            assert!(crate::input::codes(keys).is_some(), "{keys}");
        }
        assert!(crate::input::codes("Ctrl+Nonsense").is_none());
    }
}
