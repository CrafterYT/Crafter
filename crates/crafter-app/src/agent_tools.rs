//! The tools that agents get from Crafter (build spec, section 9.5). Each call is checked
//! here again.

use std::sync::{Arc, LazyLock};

use crafter_bridge::agents::Reply;
use crafter_core::Result;
use crafter_core::ids::MessageId;
use crafter_core::vault::{Answer, Query};
use crafter_core::zones::Op;
use crafter_herald::Herald;
use crafter_permissions::{Ask, Gate, Session, Verdict, fsops};
use regex::Regex;
use serde_json::{Value, json};

use crate::vault::Vault;

const MAX_HITS: usize = 20;
/// About 8,000 tokens.
const MAX_NOTE: usize = 32 * 1024;
const MAX_FILE: u64 = 4 << 20;
const MAX_OUTLINE: usize = 400;

/// The steward works without the user, so it never asks for more than it has.
fn may_ask(role: &str) -> bool {
    role != "steward"
}

/// Which tools a role has, as MCP describes them.
pub(crate) fn list(role: &str, uses_pc: bool) -> Value {
    let tool = |name: &str, about: &str, fields: Value, needed: Value| {
        json!({"name": name, "description": about,
            "inputSchema": {"type": "object", "properties": fields, "required": needed}})
    };
    let text = |about: &str| json!({"type": "string", "description": about});
    let mut tools = vec![
        tool(
            "crafter_find",
            "Search the user's notes. Returns titles and summaries. Do this before reading files.",
            json!({"query": text("Words to look for"), "limit": {"type": "integer"}}),
            json!(["query"]),
        ),
        tool(
            "crafter_read_note",
            "Read one note, or one section of it.",
            json!({"path": text("The path from crafter_find"), "section": text("A heading")}),
            json!(["path"]),
        ),
        tool(
            "crafter_outline",
            "Headings or symbols of a file with their line numbers, to read only what is needed.",
            json!({"path": text("The file")}),
            json!(["path"]),
        ),
    ];
    if may_ask(role) {
        tools.push(tool(
            "crafter_request_access",
            "Ask the user for a path that is locked. Returns when the user has decided.",
            json!({
                "path": text("The narrowest path that is enough"),
                "op": {"type": "string", "enum": ["read", "create", "edit", "delete", "run"]},
                "why": text("Why the task needs it, for the user"),
                "card": text("Only to answer a question of the user: the id of the card"),
            }),
            json!(["path", "op", "why"]),
        ));
    }
    let texts =
        |about: &str| json!({"type": "array", "items": {"type": "string"}, "description": about});
    match role {
        "herald" | "steward" => {}
        "king" => tools.push(tool(
            "crafter_submit_plan",
            "Hand in the plan. This ends your work.",
            json!({"steps": {"type": "array", "items": {"type": "object",
                "properties": {
                    "title": text("A few words"),
                    "role": text("scout or builder"),
                    "goal": text("Everything the agent has to know"),
                    "done_when": texts("What a reviewer can check"),
                    "depends_on": {"type": "array", "items": {"type": "integer"},
                        "description": "Numbers of earlier steps, from 1"},
                    "paths": texts("What it may change, like src\\\\search. Empty: all"),
                },
                "required": ["title", "role", "goal", "done_when"]}}}),
            json!(["steps"]),
        )),
        "reviewer" => tools.push(tool(
            "crafter_submit_review",
            "Hand in the review. This ends your work.",
            json!({
                "verdict": {"type": "string", "enum": ["accept", "revise", "reject"]},
                "findings": {"type": "array", "items": {"type": "object",
                    "properties": {"file": text("Its path"), "line": {"type": "integer"},
                        "problem": text("What is wrong, and when it shows")},
                    "required": ["problem"]}},
            }),
            json!(["verdict"]),
        )),
        _ => {
            tools.push(tool(
                "crafter_submit_result",
                "Hand in the result. This ends your work.",
                json!({
                    "status": {"type": "string",
                        "enum": ["completed", "partial", "failed", "needs_user"]},
                    "summary": text("What was done or found"),
                    "checks": {"type": "array", "items": {"type": "object",
                        "properties": {"name": text("The exact command"),
                            "passed": {"type": "boolean"}},
                        "required": ["name", "passed"]}},
                    "open_items": texts("What is not done"),
                    "next": text("What should happen next"),
                }),
                json!(["status", "summary"]),
            ));
            tools.push(tool(
                "crafter_lesson",
                "After you corrected a mistake that others can make too. Crafter keeps it.",
                json!({"symptom": text("What went wrong, as the message says it"),
                    "cause": text("Why"), "fix": text("What helps"),
                    "verification": text("The exact command that now passes")}),
                json!(["symptom", "cause", "fix", "verification"]),
            ));
            tools.push(tool(
                "crafter_checkpoint",
                "Write down where you are, after each larger step.",
                json!({"title": text("A few words"), "summary": text("What was done"),
                    "next": text("What comes next")}),
                json!(["title", "summary"]),
            ));
        }
    }
    if role == "hand" && uses_pc {
        tools.extend(crate::hand::tools());
    }
    if role == "herald" && uses_pc {
        let own = crate::hand::tools().into_iter();
        tools.extend(own.filter(|tool| crate::hand::opens(tool["name"].as_str().unwrap_or(""))));
    }
    if role == "herald" {
        tools.push(tool(
            "crafter_status",
            "What the hive is doing now, what waits for the user, and the last errors.",
            json!({}),
            json!([]),
        ));
        tools.push(tool(
            "crafter_propose",
            "Suggest something. The user sees a button below your answer and decides.",
            json!({
                "kind": {"type": "string", "enum": PROPOSALS,
                    "description": "handoff: work for King. playbook: start a saved workflow. \
                        reminder: tell the user something later. note: a note to open."},
                "title": text("handoff: a few words"),
                "goal": text("handoff: what is to be done, with all King needs to know"),
                "why": text("handoff: why, in one sentence"),
                "to": {"type": "string", "enum": ["king", "hand"], "description": "handoff"},
                "path": text("note: its path from crafter_find"),
                "name": text("playbook: its title"),
                "when": text("reminder: such as tomorrow at 9:00"),
                "text": text("reminder: what to say"),
            }),
            json!(["kind"]),
        ));
        tools.push(tool(
            "crafter_remember_request",
            "Keep one fact about the user, when the user asks for it in this message.",
            json!({
                "text": text("One short sentence, in the user's words"),
                "section": {"type": "string", "enum": ["profile", "style", "routines", "setup"]},
            }),
            json!(["text", "section"]),
        ));
    }
    tools.into()
}

/// What Herald may suggest.
const PROPOSALS: [&str; 4] = ["handoff", "playbook", "reminder", "note"];

/// `None` if the tool is one that all agents have.
pub(crate) fn of_herald(herald: &Herald, tool: &str, input: &Value) -> Option<Reply> {
    let done = match tool {
        "crafter_status" => Ok(herald.status()),
        "crafter_propose" => {
            let kind = input["kind"].as_str().unwrap_or_default();
            if PROPOSALS.contains(&kind) {
                herald.propose(kind, input)
            } else {
                Err(format!("Kinds: {}.", PROPOSALS.join(", ")))
            }
        }
        "crafter_remember_request" => {
            let given = |name: &str| input[name].as_str().unwrap_or_default().trim();
            herald.remember(given("section"), given("text"))
        }
        _ => return None,
    };
    Some(reply(done))
}

pub(crate) fn reply(done: std::result::Result<String, String>) -> Reply {
    match done {
        Ok(text) => Reply::Done(text.into()),
        Err(reason) => Reply::Failed(reason),
    }
}

pub(crate) async fn call(
    gate: &Arc<Gate>,
    vault: &Arc<Vault>,
    session: &Session,
    tool: &str,
    input: &Value,
) -> std::result::Result<String, String> {
    let given = |name: &str| input[name].as_str().unwrap_or_default().trim().to_owned();
    let ask = |op, reason: String| Ask {
        who: session.who.clone(),
        op,
        path: given("path"),
        base: Some(session.base.clone()),
        reason,
    };
    match tool {
        "crafter_request_access" if may_ask(&session.who.role) => {
            let op = Op::ALL.into_iter().find(|op| op.id() == given("op"));
            let (Some(op), why) = (op, given("why")) else {
                return Err("The op has to be read, create, edit, delete or run.".into());
            };
            if why.is_empty() {
                return Err("Say why the task needs it.".into());
            }
            let card = Some(given("card"))
                .filter(|card| !card.is_empty())
                .map(MessageId);
            match gate.request_access(ask(op, why), card).await {
                Verdict::Allowed(place) => Ok(format!("Allowed: {} {place}", op.id())),
                Verdict::Denied(reason) => Err(reason),
                Verdict::Challenged { card, question } => Err(format!(
                    "The user asks: {question} Ask again with a better reason or a narrower \
                     path, and card {}.",
                    card.0
                )),
            }
        }
        "crafter_find" | "crafter_read_note" | "crafter_outline" => {
            let (gate, vault, tool) = (gate.clone(), vault.clone(), tool.to_owned());
            let limit = input["limit"]
                .as_u64()
                .map_or(8, |n| n as usize)
                .clamp(1, MAX_HITS);
            let (query, path, section) = (given("query"), given("path"), given("section"));
            let ask = ask(Op::Read, String::new());
            let work = move || -> Result<String> {
                match tool.as_str() {
                    "crafter_find" => find(&vault, query, limit),
                    "crafter_read_note" => read_note(&vault, path, &section),
                    _ => {
                        let bytes = fsops::read(&gate, &ask, MAX_FILE)?;
                        Ok(outline(&String::from_utf8_lossy(&bytes), &path))
                    }
                }
            };
            match tokio::task::spawn_blocking(work).await {
                Ok(done) => done.map_err(|error| error.to_string()),
                Err(_) => Err("Crafter failed at this.".into()),
            }
        }
        _ => Err(format!("{tool} is not one of your tools.")),
    }
}

fn find(vault: &Vault, query: String, limit: usize) -> Result<String> {
    let Answer::Search { hits, .. } = vault.ask(Query::Search(query))? else {
        return Ok(String::new());
    };
    if hits.is_empty() {
        return Ok("No note matches.".into());
    }
    let hits = hits.into_iter().filter(|hit| !vault.is_withheld(&hit.path));
    let hits = hits.take(limit);
    Ok(hits
        .map(|hit| {
            format!(
                "{} ({}) {}\n  {}\n",
                hit.path, hit.kind, hit.title, hit.summary
            )
        })
        .collect())
}

fn read_note(vault: &Vault, path: String, section: &str) -> Result<String> {
    let Answer::Note(note) = vault.ask(Query::Note(path))? else {
        return Ok(String::new());
    };
    if vault.is_withheld(&note.path) {
        let why = "This note is kept from agents while requests go to OmniRoute.";
        return Err(crafter_core::CrafterError::app(why));
    }
    let body = match section {
        "" => note.body.as_str(),
        name => part(&note.body, name).unwrap_or("This note has no such section."),
    };
    let mut text = format!("# {}\n{}\n\n{body}", note.title, note.summary);
    if text.len() > MAX_NOTE {
        text.truncate(text.floor_char_boundary(MAX_NOTE));
        text.push_str("\n… (cut; ask for one section)");
    }
    Ok(text)
}

fn heading(line: &str) -> Option<(usize, &str)> {
    let depth = line.bytes().take_while(|b| *b == b'#').count();
    let name = line.get(depth..)?.strip_prefix(' ')?;
    (1..=6).contains(&depth).then_some((depth, name.trim()))
}

/// From a heading to the next one that is not below it.
fn part<'a>(body: &'a str, name: &str) -> Option<&'a str> {
    let mut start = None;
    let mut at = 0;
    for line in body.split_inclusive('\n') {
        if let Some((depth, title)) = heading(line) {
            match start {
                Some((from, of)) if depth <= of => return body.get(from..at),
                None if title.eq_ignore_ascii_case(name) => start = Some((at, depth)),
                _ => {}
            }
        }
        at += line.len();
    }
    body.get(start?.0..)
}

static SYMBOL: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^\s*(?:(?:pub(?:\([^)]*\))?|export|default|async|static|const|unsafe|public|private|",
        r"protected|internal|abstract|final|override|virtual|inline|extern)\s+)*",
        r"(?:fn|struct|enum|trait|impl|mod|class|def|interface|function|type|namespace|module|",
        r"macro_rules!|component)\b\s*[\w<&'(]",
        // A C function: starts at the margin and does not end with a semicolon.
        r"|^[A-Za-z_][\w:<>,*&\s]*[\s*&][~\w:]+\([^;]*$",
    ))
    .ok()
});

fn outline(text: &str, path: &str) -> String {
    let is_note = path.to_ascii_lowercase().ends_with(".md");
    let wanted = |line: &str| match is_note {
        true => heading(line).is_some(),
        false => SYMBOL.as_ref().is_some_and(|symbol| symbol.is_match(line)),
    };
    let lines = text.lines().enumerate().filter(|(_, line)| wanted(line));
    let mut found: Vec<_> = lines
        .take(MAX_OUTLINE + 1)
        .map(|(n, line)| {
            let line: String = line.trim_end().chars().take(160).collect();
            format!("{:>5}  {line}", n + 1)
        })
        .collect();
    if found.is_empty() {
        return format!(
            "Nothing to outline. The file has {} lines.",
            text.lines().count()
        );
    }
    if found.len() > MAX_OUTLINE {
        found[MAX_OUTLINE] = "       … and more".into();
    }
    found.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outlines_show_headings_and_symbols() {
        let note = "# A\ntext\n## B\nmore\n#not\n# C\n";
        assert_eq!(outline(note, "x.md"), "    1  # A\n    3  ## B\n    6  # C");
        assert_eq!(part(note, "b"), Some("## B\nmore\n#not\n"));
        assert_eq!(part(note, "A"), Some("# A\ntext\n## B\nmore\n#not\n"));
        assert_eq!(part(note, "Z"), None);
        let code = "use a;\npub async fn go() {\n    let x = 1;\n}\nclass A:\n  def b(self):\n\
            int main(int argc) {\n  return f(1);\nexport default function App() {\n";
        let found = outline(code, "x");
        let lines: Vec<_> = found
            .lines()
            .map(|l| l.trim_start().split(' ').next().unwrap())
            .collect();
        assert_eq!(lines, ["2", "5", "6", "7", "9"]);
    }

    #[test]
    fn herald_opens_apps_and_no_more() {
        assert_eq!(list("builder", true).as_array().unwrap().len(), 7);
        assert_eq!(list("herald", false).as_array().unwrap().len(), 7);
        assert_eq!(list("herald", true).as_array().unwrap().len(), 9);
        assert_eq!(list("steward", true).as_array().unwrap().len(), 3);
    }
}
