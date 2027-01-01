//! Claude Code runs this before and after every tool. It asks Crafter whether the tool may
//! run. Whatever goes wrong here, the answer is "no" (build spec, section 9.4).

use std::io::{Read, stdin};

use crafter_bridge::agents::{Ask, PIPE, Reply, Request, TOKEN, ask, shorten};
use serde_json::{Value, json};

fn main() {
    let mut text = String::new();
    let event = stdin()
        .read_to_string(&mut text)
        .ok()
        .and_then(|_| serde_json::from_str::<Value>(&text).ok());
    match event {
        // Reports tell what happened. Nothing depends on them.
        Some(event) if event["hook_event_name"] != "PreToolUse" => {
            let _ = send(done(&event));
        }
        Some(event) => decide(send(question(event))),
        None => decide(Err("Crafter could not read the question.".into())),
    }
}

fn send(ask_: Ask) -> Result<Reply, String> {
    let given = |name| std::env::var(name).map_err(|_| "This is not a session of Crafter.");
    let (pipe, token) = (given(PIPE)?, given(TOKEN)?);
    ask(&pipe, &Request { token, ask: ask_ })
        .map_err(|_| "Crafter does not answer, so nothing is allowed.".into())
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn question(mut event: Value) -> Ask {
    let mut input = event["tool_input"].take();
    shorten(&mut input);
    Ask::Tool {
        name: text(&event["tool_name"]),
        input,
        cwd: text(&event["cwd"]),
        use_id: text(&event["tool_use_id"]),
    }
}

fn done(event: &Value) -> Ask {
    Ask::Done {
        name: text(&event["tool_name"]),
        use_id: text(&event["tool_use_id"]),
        ok: event["hook_event_name"] == "PostToolUse",
        ms: event["duration_ms"].as_u64().unwrap_or(0),
    }
}

fn decide(reply: Result<Reply, String>) {
    let (decision, reason) = match reply {
        Ok(Reply::Allow) => ("allow", String::new()),
        Ok(Reply::Deny(reason) | Reply::Failed(reason)) | Err(reason) => ("deny", reason),
        Ok(Reply::Done(_)) => ("deny", "Crafter gave no decision.".into()),
    };
    let answer = json!({"hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": decision,
        "permissionDecisionReason": reason,
    }});
    println!("{answer}");
}
