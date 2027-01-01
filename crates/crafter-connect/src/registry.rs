use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crafter_config::{read_document, write_document};
use crafter_core::money;
use crafter_core::{CrafterError, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Class, Held, Judged, Visits, browser, secrets, seed};

/// One server, as `connections.toml` keeps it. Keys are only named here.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Connection {
    pub id: String,
    pub label: String,
    /// Off until its tools were looked at.
    #[serde(default)]
    pub on: bool,
    /// Words by which the user means this connection.
    #[serde(default)]
    pub words: Vec<String>,
    /// A server on the web …
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    /// … or a program on this PC.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub command: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// Names of environment variables whose values are in the Credential Manager.
    #[serde(default)]
    pub secrets: Vec<String>,
    /// Who may use it.
    #[serde(default)]
    pub roles: Vec<String>,
    /// Follows the rules for browsers as well.
    #[serde(default)]
    pub browser: bool,
    #[serde(default)]
    pub tools: BTreeMap<String, Class>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    connection: Vec<Connection>,
}

/// `github` and `list_issues` of `mcp__github__list_issues`.
pub fn tool_name(name: &str) -> Option<(&str, &str)> {
    name.strip_prefix("mcp__")?.split_once("__")
}

/// Everything that is in a call, one line for each part.
pub(crate) fn preview(input: &Value) -> String {
    let Some(parts) = input.as_object() else {
        return input.to_string();
    };
    let line = |(name, value): (&String, &Value)| match value {
        Value::String(text) => format!("{name}: {text}"),
        other => format!("{name}: {other}"),
    };
    parts.iter().map(line).collect::<Vec<_>>().join("\n")
}

/// Only these do more than read.
const HANDS: [&str; 2] = ["builder", "hand"];

impl Connection {
    /// The GitHub server of GitHub itself, only for reading. See docs/interfaces.md.
    pub fn github() -> Self {
        Self {
            id: "github".into(),
            label: "GitHub".into(),
            words: ["github", "pull request", "issue", "issues"]
                .map(Into::into)
                .into(),
            url: "https://api.githubcopilot.com/mcp/readonly".into(),
            headers: BTreeMap::from([("Authorization".into(), "Bearer ${GITHUB_PAT}".into())]),
            secrets: vec!["GITHUB_PAT".into()],
            roles: ["herald", "steward", "scout"].map(Into::into).into(),
            ..Self::default()
        }
    }

    /// Microsoft's Playwright server with a profile of its own.
    pub fn browser(profile: &std::path::Path) -> Self {
        Self {
            id: "browser".into(),
            label: "Browser".into(),
            words: ["browser", "website", "web page"].map(Into::into).into(),
            command: "npx".into(),
            args: vec![
                "-y".into(),
                "@playwright/mcp@0.0.88".into(),
                "--browser=msedge".into(),
                format!("--user-data-dir={}", profile.display()),
            ],
            roles: vec!["hand".into()],
            browser: true,
            ..Self::default()
        }
    }

    fn problem(&self) -> Option<&'static str> {
        let is_id = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        let is_name = |name: &String| {
            let own = ["ANTHROPIC", "CLAUDE", "CRAFTER", "NODE_", "PATH"];
            !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
                && !own.iter().any(|start| name.starts_with(start))
        };
        let local =
            self.url.starts_with("http://127.0.0.1") || self.url.starts_with("http://localhost");
        if self.id.is_empty() || !self.id.chars().all(is_id) || self.id == "crafter" {
            Some("The name needs small letters, digits or -, and cannot be crafter.")
        } else if self.url.is_empty() == self.command.is_empty() {
            Some("Give either an address or a command.")
        } else if !self.url.is_empty() && !self.url.starts_with("https://") && !local {
            Some("The address has to start with https://.")
        } else if !self.secrets.iter().all(is_name) {
            Some("A key needs a name such as GITHUB_PAT.")
        } else {
            None
        }
    }

    /// Its entry for Claude Code. `${NAME}` is filled in from the environment there.
    pub fn server(&self) -> Value {
        if !self.url.is_empty() {
            return json!({"type": "http", "url": self.url, "headers": self.headers});
        }
        let mut env: BTreeMap<&str, String> = self
            .secrets
            .iter()
            .map(|name| (name.as_str(), format!("${{{name}}}")))
            .collect();
        // It must not speak to Crafter in the name of the agent.
        env.insert("CRAFTER_PIPE", String::new());
        env.insert("CRAFTER_SESSION_TOKEN", String::new());
        // `npx` is a script, and only the command prompt starts those.
        let (command, args) = match self.command == "npx" {
            true => {
                let mut args = vec!["/c".to_owned(), self.command.clone()];
                args.extend(self.args.iter().cloned());
                ("cmd", args)
            }
            false => (self.command.as_str(), self.args.clone()),
        };
        json!({"command": command, "args": args, "env": env})
    }

    pub fn class(&self, tool: &str) -> Class {
        self.tools.get(tool).copied().unwrap_or(Class::Unclassified)
    }

    pub fn is_meant_in(&self, text: &str) -> bool {
        let text = format!(" {} ", text.to_lowercase());
        let is_in = |word: &String| {
            let word = word.to_lowercase();
            text.match_indices(&word).any(|(at, found)| {
                let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
                edge(text[..at].chars().next_back())
                    && edge(text[at + found.len()..].chars().next())
            })
        };
        !text.trim().is_empty() && self.words.iter().any(is_in)
    }

    /// Whether an agent may make this call now.
    pub fn judge(
        &self,
        role: &str,
        tool: &str,
        input: &Value,
        visits: &Visits,
        risky: &[String],
    ) -> Judged {
        if !self.on || !self.roles.iter().any(|known| known == role) {
            return Judged::Refuse(format!("{} is not one of your connections.", self.label));
        }
        let class = self.class(tool);
        if class != Class::Read && class != Class::Unclassified && !HANDS.contains(&role) {
            return Judged::Refuse(format!("You may only read from {}.", self.label));
        }
        match class {
            Class::Unclassified => Judged::Refuse(format!(
                "The user has not decided yet what {tool} may do. That is done in Settings, \
                 Connections."
            )),
            _ if self.browser => browser::judge(tool, input, visits, risky),
            Class::Read | Class::Draft => Judged::Run,
            _ if money::pays(tool) => Judged::Refuse(money::NO.into()),
            Class::Outbound | Class::Destructive => Judged::Hold(Held {
                class,
                detail: format!("use {tool} of {}", self.label),
                preview: preview(input),
            }),
        }
    }
}

/// All of them, and their file.
pub struct Connections {
    path: PathBuf,
    all: Mutex<Vec<Connection>>,
}

impl Connections {
    /// Without a file nothing is connected. A broken one connects nothing either.
    pub fn open(path: PathBuf) -> (Self, Option<CrafterError>) {
        let read = || -> Result<Vec<Connection>> {
            let text = read_document(&path)?.to_string();
            let file: File = toml_edit::de::from_str(&text).map_err(|e| {
                CrafterError::app(format!("connections.toml is not right: {}", e.message()))
            })?;
            match file.connection.iter().find_map(Connection::problem) {
                Some(problem) => Err(CrafterError::app(format!("connections.toml: {problem}"))),
                None => Ok(file.connection),
            }
        };
        let (all, problem) = match read() {
            Ok(all) => (all, None),
            Err(error) => (Vec::new(), Some(error)),
        };
        let all = Mutex::new(all);
        (Self { path, all }, problem)
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Connection>> {
        self.all.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn all(&self) -> Vec<Connection> {
        self.lock().clone()
    }

    pub fn get(&self, id: &str) -> Option<Connection> {
        self.lock().iter().find(|one| one.id == id).cloned()
    }

    /// The ones a role gets for a request. Without words of the user, all that it may use.
    pub fn granted(&self, role: &str, request: Option<&str>) -> Vec<Connection> {
        let all = self.all().into_iter();
        all.filter(|one| one.on && one.roles.iter().any(|known| known == role))
            .filter(|one| request.is_none_or(|text| one.is_meant_in(text)))
            .collect()
    }

    fn change(&self, change: impl FnOnce(&mut Vec<Connection>) -> Result<()>) -> Result<()> {
        // A broken file is never overwritten: whatever stands in it is the user's.
        let (_, broken) = Self::open(self.path.clone());
        if let Some(broken) = broken {
            return Err(broken);
        }
        let mut all = self.lock();
        let mut new = all.clone();
        change(&mut new)?;
        let file = File { connection: new };
        let document = toml_edit::ser::to_document(&file)
            .map_err(|e| CrafterError::app("Connections cannot be saved.").with_source(e))?;
        write_document(&self.path, &document)?;
        *all = file.connection;
        Ok(())
    }

    fn with(&self, id: &str, change: impl FnOnce(&mut Connection) -> Result<()>) -> Result<()> {
        self.change(|all| {
            let one = all.iter_mut().find(|one| one.id == id);
            change(one.ok_or_else(|| CrafterError::app("There is no such connection."))?)
        })
    }

    /// A new one is off.
    pub fn add(&self, new: Connection) -> Result<()> {
        if let Some(problem) = new.problem() {
            return Err(CrafterError::app(problem));
        }
        self.change(|all| {
            if all.iter().any(|one| one.id == new.id) {
                return Err(CrafterError::app("There is a connection with this name."));
            }
            all.push(Connection { on: false, ..new });
            Ok(())
        })
    }

    pub fn remove(&self, id: &str) -> Result<()> {
        let gone = self.get(id);
        self.change(|all| {
            all.retain(|one| one.id != id);
            Ok(())
        })?;
        for name in gone.iter().flat_map(|one| &one.secrets) {
            secrets::forget(id, name)?;
        }
        Ok(())
    }

    /// The tools that the server really has. The first time each gets a guess; later new ones
    /// stay undecided, and ones that are gone are forgotten.
    pub fn found(&self, id: &str, tools: &[String]) -> Result<()> {
        self.with(id, |one| {
            let is_first = one.tools.is_empty();
            one.tools = tools
                .iter()
                .map(|tool| {
                    let guess = if is_first {
                        seed(tool)
                    } else {
                        Class::Unclassified
                    };
                    (tool.clone(), one.tools.get(tool).copied().unwrap_or(guess))
                })
                .collect();
            Ok(())
        })
    }

    pub fn classify(&self, id: &str, tool: &str, class: Class) -> Result<()> {
        self.with(id, |one| {
            let known = one.tools.get_mut(tool);
            *known.ok_or_else(|| CrafterError::app("There is no such tool."))? = class;
            Ok(())
        })
    }

    pub fn switch(&self, id: &str, on: bool) -> Result<()> {
        self.with(id, |one| {
            if on && one.tools.is_empty() {
                let text = "Look for its tools first, and check what each may do.";
                return Err(CrafterError::app(text));
            }
            one.on = on;
            Ok(())
        })
    }

    pub fn allow_role(&self, id: &str, role: &str, on: bool) -> Result<()> {
        self.with(id, |one| {
            one.roles.retain(|known| known != role);
            if on {
                one.roles.push(role.to_owned());
            }
            Ok(())
        })
    }

    /// What Claude Code needs in its environment for them.
    pub fn secrets(of: &[Connection]) -> Vec<(String, String)> {
        let names = of
            .iter()
            .flat_map(|one| one.secrets.iter().map(|name| (&one.id, name)));
        names
            .filter_map(|(id, name)| Some((name.clone(), secrets::read(id, name)?)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mail() -> Connection {
        Connection {
            id: "mail".into(),
            label: "Mail".into(),
            on: true,
            words: vec!["mail".into(), "e-mail".into()],
            command: "mail-server".into(),
            roles: ["herald", "hand", "builder"].map(Into::into).into(),
            ..Connection::default()
        }
    }

    #[test]
    fn classes_decide() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("connections.toml");
        let (all, problem) = Connections::open(path.clone());
        assert!(problem.is_none());
        all.add(mail()).unwrap();
        assert!(all.add(mail()).is_err());
        assert!(all.switch("mail", true).is_err());
        let tools = |names: &[&str]| {
            names
                .iter()
                .map(|&name| name.to_owned())
                .collect::<Vec<_>>()
        };
        all.found("mail", &tools(&["list_mail", "send_mail", "delete_mail"]))
            .unwrap();
        all.switch("mail", true).unwrap();
        // A tool that comes later is not guessed.
        all.found(
            "mail",
            &tools(&["list_mail", "send_mail", "delete_mail", "list_more"]),
        )
        .unwrap();

        let (again, _) = Connections::open(path);
        let one = again.get("mail").unwrap();
        assert_eq!(Some(&one), all.get("mail").as_ref());
        let judge = |role: &str, tool: &str| {
            let input = json!({"to": "sam@example.com", "text": "Hi"});
            one.judge(role, tool, &input, &Visits::default(), &[])
        };
        assert_eq!(judge("herald", "list_mail"), Judged::Run);
        for (role, tool) in [
            ("herald", "send_mail"),
            ("herald", "list_more"),
            ("scout", "list_mail"),
            ("hand", "list_more"),
            ("hand", "unheard_of"),
        ] {
            assert!(
                matches!(judge(role, tool), Judged::Refuse(_)),
                "{role} {tool}"
            );
        }
        for tool in ["send_mail", "delete_mail"] {
            let Judged::Hold(held) = judge("hand", tool) else {
                panic!("{tool} is not held");
            };
            assert!(
                held.preview.contains("to: sam@example.com") && held.preview.contains("text: Hi")
            );
        }
        assert_eq!(all.granted("herald", Some("Any new mail?")).len(), 1);
        assert_eq!(
            all.granted("herald", Some("How do mailboxes work?")).len(),
            0
        );
        assert_eq!(all.granted("herald", Some("")).len(), 0);
        assert_eq!(all.granted("herald", None).len(), 1);
        all.remove("mail").unwrap();
        assert!(all.all().is_empty());
    }

    #[test]
    fn a_broken_file_connects_nothing_and_stays() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("connections.toml");
        let text = "[[connection]]\nid = \"crafter\"\nlabel = \"x\"\ncommand = \"y\"\n";
        std::fs::write(&path, text).unwrap();
        let (all, problem) = Connections::open(path.clone());
        assert!(problem.is_some() && all.all().is_empty());
        assert!(all.add(mail()).is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), text);
    }

    #[test]
    fn keys_are_only_named() {
        let server = Connection::github().server();
        assert_eq!(server["headers"]["Authorization"], "Bearer ${GITHUB_PAT}");
        let mut one = mail();
        one.secrets = vec!["MAIL_KEY".into()];
        assert_eq!(one.server()["env"]["MAIL_KEY"], "${MAIL_KEY}");
        assert_eq!(one.server()["env"]["CRAFTER_SESSION_TOKEN"], "");
        for bad in ["ANTHROPIC_BASE_URL", "PATH", "a b"] {
            one.secrets = vec![bad.into()];
            assert!(one.problem().is_some(), "{bad}");
        }
        let own = Connection::browser(std::path::Path::new("C:/p"));
        assert!(own.problem().is_none() && Connection::github().problem().is_none());
        assert_eq!(own.server()["command"], "cmd");
    }
}
