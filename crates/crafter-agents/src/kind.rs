use std::ffi::OsString;
use std::path::{Path, PathBuf};

use serde_json::Value;

#[derive(Debug, PartialEq, Eq)]
pub struct Kind {
    pub id: &'static str,
    pub label: &'static str,
    /// Where the code goes when it works.
    pub company: &'static str,
    /// Its program. Empty: the user names one.
    pub program: &'static str,
    /// The page with the official instructions.
    pub install: &'static str,
    pub terms: &'static str,
    /// Without support nothing of it is read or started.
    pub supported: bool,
}

const fn later(id: &'static str, label: &'static str, company: &'static str) -> Kind {
    Kind {
        id,
        label,
        company,
        program: "",
        install: "",
        terms: "",
        supported: false,
    }
}

pub static KINDS: [Kind; 6] = [
    Kind {
        id: "codex",
        label: "Codex",
        company: "OpenAI",
        program: "codex",
        install: "https://learn.chatgpt.com/docs/codex/cli",
        terms: "https://openai.com/policies/",
        supported: true,
    },
    Kind {
        id: "copilot",
        label: "Copilot CLI",
        company: "GitHub",
        program: "copilot",
        install: "https://docs.github.com/en/copilot/how-tos/copilot-cli/set-up-copilot-cli/install-copilot-cli",
        terms: "https://docs.github.com/site-policy",
        supported: true,
    },
    Kind {
        id: "custom",
        label: "Your own",
        company: "whoever makes it",
        program: "",
        install: "",
        terms: "",
        supported: true,
    },
    later("antigravity", "Antigravity CLI", "Google"),
    later("antigravity-app", "Antigravity app", "Google"),
    later("vscode", "VS Code Copilot Chat", "GitHub"),
];

impl Kind {
    pub fn of(id: &str) -> Option<&'static Self> {
        KINDS.iter().find(|kind| kind.id == id)
    }

    /// Where it keeps its sessions.
    pub fn folder(&self) -> Option<PathBuf> {
        let (moved, name, inside) = match self.id {
            "codex" => ("CODEX_HOME", ".codex", "sessions"),
            "copilot" => ("COPILOT_HOME", ".copilot", "session-state"),
            _ => return None,
        };
        let home = || Some(PathBuf::from(std::env::var_os("USERPROFILE")?).join(name));
        let base = std::env::var_os(moved).map(PathBuf::from).or_else(home)?;
        Some(base.join(inside))
    }

    /// Variables of its own that it may see. Never any of Crafter or Claude.
    pub fn variables(&self) -> &'static [&'static str] {
        match self.id {
            "codex" => &["CODEX_HOME"],
            "copilot" => &["COPILOT_HOME"],
            _ => &[],
        }
    }
}

/// Looks for a program the way a terminal does. `None` if it is not installed.
pub fn find(program: &str) -> Option<PathBuf> {
    let given = Path::new(program);
    if program.is_empty() {
        return None;
    }
    if given.is_absolute() {
        return given.is_file().then(|| given.to_owned());
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        // VS Code puts a stand-in there that only offers to install the real one.
        .filter(|folder| folder.is_absolute() && !folder.ends_with("copilot-shim"))
        .flat_map(|folder| ["exe", "cmd"].map(|kind| folder.join(format!("{program}.{kind}"))))
        .find(|file| file.is_file())
}

/// How to give it one task without a window, in a folder of its own. The task itself goes in
/// through its input, or as the last argument (`true`).
pub fn arguments(kind: &Kind, folder: &Path, resume: Option<&str>) -> (Vec<OsString>, bool) {
    let mut args: Vec<OsString> = Vec::new();
    match kind.id {
        "codex" => {
            // Its own sandbox stays on: it can only write below this folder.
            args.extend(
                [
                    "exec",
                    "--json",
                    "--sandbox",
                    "workspace-write",
                    "--skip-git-repo-check",
                    "-C",
                ]
                .map(Into::into),
            );
            args.push(folder.into());
            if let Some(id) = resume {
                args.extend(["resume", id].map(Into::into));
            }
            args.push("-".into());
            (args, false)
        }
        "copilot" => {
            // It may write files, but not run commands.
            args.extend(["--silent", "--no-ask-user", "--allow-tool=write"].map(Into::into));
            if let Some(id) = resume {
                args.push(format!("--resume={id}").into());
            }
            args.push("-p".into());
            (args, true)
        }
        _ => (args, false),
    }
}

/// One line of its output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    Session(String),
    Text(String),
    Tokens { input: u64, output: u64 },
    Failed(String),
    Nothing,
}

pub fn listen(kind: &Kind, line: &str) -> Said {
    if kind.id != "codex" {
        return Said::Text(line.to_owned());
    }
    // The events of `codex exec --json`. Everything unknown is passed over.
    let Ok(event) = serde_json::from_str::<Value>(line) else {
        return Said::Nothing;
    };
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    match event["type"].as_str().unwrap_or_default() {
        "thread.started" => Said::Session(text(&event["thread_id"])),
        "turn.completed" => Said::Tokens {
            input: event["usage"]["input_tokens"].as_u64().unwrap_or(0),
            output: event["usage"]["output_tokens"].as_u64().unwrap_or(0),
        },
        "turn.failed" => Said::Failed(text(&event["error"]["message"])),
        "error" => Said::Failed(text(&event["message"])),
        "item.completed" => match event["item"]["type"].as_str().unwrap_or_default() {
            "agent_message" => Said::Text(text(&event["item"]["text"])),
            "command_execution" => Said::Text(format!("$ {}", text(&event["item"]["command"]))),
            _ => Said::Nothing,
        },
        _ => Said::Nothing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_keeps_its_sandbox_and_is_understood() {
        let codex = Kind::of("codex").unwrap();
        let (args, last) = arguments(codex, Path::new("C:/copy"), Some("abc"));
        let line = args.join(" ".as_ref()).into_string().unwrap();
        assert!(!last && line.contains("--sandbox workspace-write"));
        assert!(line.ends_with("-C C:/copy resume abc -"), "{line}");
        for kind in &KINDS {
            let (args, _) = arguments(kind, Path::new("C:/copy"), None);
            let line = args.join(" ".as_ref()).into_string().unwrap();
            for bad in ["bypass", "yolo", "allow-all", "danger"] {
                assert!(!line.contains(bad), "{line}");
            }
        }
        let said = |line: &str| listen(codex, line);
        assert_eq!(
            said(r#"{"type":"thread.started","thread_id":"t1"}"#),
            Said::Session("t1".into())
        );
        let usage = r#"{"type":"turn.completed","usage":{"input_tokens":5,"cached_input_tokens":1,"output_tokens":7}}"#;
        assert_eq!(
            said(usage),
            Said::Tokens {
                input: 5,
                output: 7
            }
        );
        let text =
            r#"{"type":"item.completed","item":{"id":"i","type":"agent_message","text":"Hi"}}"#;
        assert_eq!(said(text), Said::Text("Hi".into()));
        for odd in ["", "{", r#"{"type":"new.thing"}"#, "[]"] {
            assert_eq!(said(odd), Said::Nothing);
        }
    }

    #[test]
    fn programs_are_found_without_running_them() {
        assert_eq!(find(""), None);
        assert_eq!(find("surely-not-there-1234"), None);
        assert!(find("cmd").is_some_and(|path| path.is_absolute()));
    }
}
