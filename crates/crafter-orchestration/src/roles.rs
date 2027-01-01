//! `agents.toml`: the roles as data (build spec, section 4.2).

use crafter_core::{CrafterError, Result};
use crafter_permissions::ShellPolicy;
use serde::Deserialize;

const OWN: &str = include_str!("agents.toml");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Shell {
    Off,
    Ask,
    Green,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Role {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub about: String,
    pub tools: Vec<String>,
    shell: Shell,
    #[serde(default)]
    prompt: String,
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

impl Role {
    pub fn shell(&self) -> ShellPolicy {
        match self.shell {
            Shell::Off => ShellPolicy::Off,
            Shell::Ask => ShellPolicy::Ask,
            Shell::Green => ShellPolicy::AllowInGreen,
        }
    }

    pub fn can_write(&self) -> bool {
        self.tools
            .iter()
            .any(|tool| tool == "Edit" || tool == "Write")
    }

    pub(crate) fn prompt(&self) -> &str {
        match self.id.as_str() {
            _ if !self.prompt.is_empty() => &self.prompt,
            "king" => include_str!("prompts/king.md"),
            "scout" => include_str!("prompts/scout.md"),
            "hand" => include_str!("prompts/hand.md"),
            "reviewer" => include_str!("prompts/reviewer.md"),
            _ => include_str!("prompts/builder.md"),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    role: Vec<Role>,
}

/// Crafter's roles with those of the user's file.
pub fn load_roles(users: &str) -> Result<Vec<Role>> {
    let read = |text: &str| {
        toml_edit::de::from_str::<File>(text)
            .map_err(|e| CrafterError::app(format!("agents.toml is not right: {}", e.message())))
    };
    let mut roles = read(OWN)?.role;
    for role in read(users)?.role {
        match roles.iter_mut().find(|known| known.id == role.id) {
            Some(known) => *known = role,
            None => roles.push(role),
        }
    }
    Ok(roles)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_builders_change_anything() {
        let roles = load_roles("").unwrap();
        let writers: Vec<_> = roles
            .iter()
            .filter(|r| r.can_write())
            .map(|r| &r.id)
            .collect();
        assert_eq!(writers, ["builder", "codex", "copilot", "custom"]);
        for role in roles.iter().filter(|role| role.id != "builder") {
            assert_eq!(role.shell(), ShellPolicy::Off, "{}", role.id);
        }
        assert!(!roles.iter().any(|role| role.id == "pilot" && role.enabled));
        // Others only work once the user has set them up.
        assert!(!roles.iter().any(|role| role.id == "codex" && role.enabled));
        let own = "[[role]]\nid = \"scout\"\nlabel = \"S\"\ntools = [\"Read\"]\nshell = \"off\"\n";
        assert_eq!(load_roles(own).unwrap().len(), roles.len());
        assert!(load_roles("[[role]]\nid = \"x\"\n").is_err());
    }
}
