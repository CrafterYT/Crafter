//! What Claude Code's own tools may do (build spec, sections 23.6 and 23.7). The hook asks
//! this before every tool. A tool that is not known here does not run.

use std::path::Path;

use crafter_core::event::Zone;
use crafter_core::zones::Op;
use serde_json::Value;

use crate::places::Place;
use crate::shell::{Screened, ShellPolicy, screen};
use crate::{Ask, Asker, Gate, Verdict};

/// The prefix of the tools that `crafter-mcp` serves. Each of them checks for itself.
pub const OWN_TOOLS: &str = "mcp__crafter__";

/// Tools that touch nothing outside the session.
const HARMLESS: [&str; 6] = [
    "TodoWrite",
    "ToolSearch",
    "TaskCreate",
    "TaskUpdate",
    "TaskList",
    "TaskGet",
];

/// A session, as far as its permissions go.
#[derive(Debug, Clone)]
pub struct Session {
    pub who: Asker,
    /// The folder it works in.
    pub base: Place,
    /// Claude Code's names of the tools it has.
    pub tools: Vec<String>,
    pub shell: ShellPolicy,
    /// The places its task may change. `None`: wherever the zones let it.
    pub scope: Option<Vec<Place>>,
}

fn denied(reason: impl Into<String>) -> Result<(), String> {
    Err(reason.into())
}

impl Gate {
    /// `Err` holds the reason for the agent. Waits when the user has to decide.
    pub async fn tool(
        &self,
        session: &Session,
        name: &str,
        input: &Value,
        cwd: &str,
    ) -> Result<(), String> {
        if name.starts_with(OWN_TOOLS) || HARMLESS.contains(&name) {
            return Ok(());
        }
        if !session.tools.iter().any(|tool| tool == name) {
            return denied(format!("{name} is not one of your tools."));
        }
        // A shell can have moved on. A place that cannot be read is no place to work from.
        let base = match cwd {
            "" => session.base.clone(),
            cwd => Place::resolve(cwd, None).map_err(|error| error.to_string())?,
        };
        let path = |key: &str| input[key].as_str().filter(|path| !path.is_empty());
        let (op, path) = match name {
            "Read" => (Op::Read, path("file_path")),
            "NotebookEdit" => (Op::Edit, path("notebook_path")),
            "Edit" | "MultiEdit" => (Op::Edit, path("file_path")),
            "Write" => (Op::Create, path("file_path")),
            "Glob" | "Grep" => return self.search(session, input, base).await,
            "Bash" | "PowerShell" => return self.shell(session, input, base).await,
            "WebFetch" | "WebSearch" => return Ok(()),
            _ => return denied(format!("Crafter does not know the tool {name}.")),
        };
        let Some(path) = path else {
            return denied(format!("{name} did not say which file."));
        };
        let exists = Place::resolve(path, Some(&base)).is_ok_and(|place| place.as_path().exists());
        let op = match op {
            Op::Create if exists => Op::Edit,
            // Without the file, `Edit` creates it.
            Op::Edit if !exists => Op::Create,
            op => op,
        };
        if op != Op::Read
            && let Some(scope) = &session.scope
        {
            let place = Place::resolve(path, Some(&base)).map_err(|error| error.to_string())?;
            if !scope.iter().any(|allowed| allowed.covers(&place)) {
                return denied(format!(
                    "{place} is not part of your task. Leave it as it is."
                ));
            }
        }
        self.authorise_for(session, op, path, base, "").await
    }

    async fn authorise_for(
        &self,
        session: &Session,
        op: Op,
        path: &str,
        base: Place,
        reason: &str,
    ) -> Result<(), String> {
        let ask = Ask {
            who: session.who.clone(),
            op,
            path: path.to_owned(),
            base: Some(base),
            reason: reason.to_owned(),
        };
        match self.authorise(ask).await {
            Verdict::Allowed(_) => Ok(()),
            Verdict::Denied(reason) => denied(format!(
                "{reason} If you need it, use crafter_request_access and say why."
            )),
            Verdict::Challenged { card, question } => denied(format!(
                "The user asks: {question} Answer with crafter_request_access, card {}.",
                card.0
            )),
        }
    }

    /// Searching a folder also reads what is locked inside it, so it needs a folder without.
    async fn search(&self, session: &Session, input: &Value, base: Place) -> Result<(), String> {
        let start = input["path"].as_str().unwrap_or_default();
        let start = Place::resolve(if start.is_empty() { "." } else { start }, Some(&base))
            .map_err(|error| error.to_string())?;
        // The pattern of `Glob` can lead somewhere else: `..\..\*` or `D:\*`.
        let pattern = ["pattern", "glob"].map(|key| input[key].as_str().unwrap_or_default());
        let is_glob = input["output_mode"].is_null() && input["glob"].is_null();
        let fixed = |pattern: &str| {
            let fixed = pattern
                .split(['*', '?', '[', '{'])
                .next()
                .unwrap_or_default();
            fixed.rfind(['/', '\\']).map(|end| fixed[..=end].to_owned())
        };
        let mut folders = vec![start.clone()];
        for pattern in pattern.iter().filter(|_| is_glob) {
            let leaves = pattern.contains("..") || Path::new(pattern).is_absolute();
            if leaves && let Some(folder) = fixed(pattern) {
                let folder = Place::resolve(&folder, Some(&start));
                folders.push(folder.map_err(|error| error.to_string())?);
            }
        }
        for folder in folders {
            if let Some(inside) = self.locked_inside(&folder) {
                return denied(format!(
                    "{inside} is locked, and it is inside {folder}. Search the folders beside it."
                ));
            }
            let base = base.clone();
            self.authorise_for(session, Op::Read, folder.as_str(), base, "To search in it.")
                .await?;
        }
        Ok(())
    }

    async fn shell(&self, session: &Session, input: &Value, base: Place) -> Result<(), String> {
        let command = input["command"].as_str().unwrap_or_default();
        if command.trim().is_empty() || session.shell == ShellPolicy::Off {
            return denied("You have no shell.");
        }
        let zone = |place: &Place| self.zone_of(place);
        let screened = match (zone(&base), screen(command, &base, zone)) {
            (_, refused @ Screened::Refuse(_)) => refused,
            (Zone::Red, _) => Screened::Refuse("This folder is locked.".into()),
            (_, Screened::Run) if session.shell == ShellPolicy::Ask => {
                Screened::Ask("Every command of this task needs your OK.".into())
            }
            (_, screened) => screened,
        };
        match screened {
            Screened::Refuse(reason) => denied(reason),
            // In yellow, running anything asks by itself.
            Screened::Run => {
                let path = base.as_str().to_owned();
                self.authorise_for(session, Op::Run, &path, base, command)
                    .await
            }
            Screened::Ask(why) => {
                let path = base.as_str().to_owned();
                let ask = Ask {
                    who: session.who.clone(),
                    op: Op::Run,
                    path,
                    base: Some(base),
                    reason: format!("{command}\n\n{why}"),
                };
                match self.ask_user(ask).await {
                    Verdict::Allowed(_) => Ok(()),
                    Verdict::Denied(reason) => denied(reason),
                    Verdict::Challenged { question, .. } => denied(format!(
                        "The user asks: {question} Say it in your answer, or use another command."
                    )),
                }
            }
        }
    }
}

/// The rules that Claude Code itself gets: the same red places, as a second lock.
pub fn deny_rules(gate: &Gate) -> Vec<String> {
    let mut rules = Vec::new();
    for place in gate.locked_places() {
        // `C:\Users\x` is `//c/Users/x` there.
        let path = place.as_str().replace('\\', "/");
        let Some((drive, rest)) = path.split_once(':') else {
            continue;
        };
        let path = format!(
            "//{}{}",
            drive.to_ascii_lowercase(),
            rest.trim_end_matches('/')
        );
        for tool in ["Read", "Edit"] {
            rules.push(format!("{tool}({path})"));
            rules.push(format!("{tool}({path}/**)"));
        }
    }
    for name in crate::engine::LOCKED_NAMES {
        let name = name.to_ascii_lowercase();
        for tool in ["Read", "Edit"] {
            rules.push(format!("{tool}(//**/{name})"));
            rules.push(format!("{tool}(//**/{name}/**)"));
        }
    }
    rules
}
