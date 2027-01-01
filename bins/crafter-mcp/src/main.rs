//! The tools that Crafter gives to its agents, as an MCP server on standard input and output.
//! It knows none of them itself: Crafter says which tools a session has and does the work
//! (build spec, section 9.5).

use std::io::{BufRead, Write, stdin, stdout};

use crafter_bridge::agents::{Ask, PIPE, Reply, Request, TOKEN, ask};
use serde_json::{Value, json};

const VERSIONS: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];

fn main() {
    std::thread::scope(|scope| {
        for line in stdin().lock().lines().map_while(Result::ok) {
            let Ok(message) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            // Without an id it is a notification, which gets no answer.
            if message.get("id").is_none() || message.get("method").is_none() {
                continue;
            }
            // A call can wait for the user, and must not hold up the others.
            scope.spawn(move || {
                let answer = match handle(&message) {
                    Ok(result) => json!({"jsonrpc": "2.0", "id": message["id"], "result": result}),
                    Err((code, text)) => json!({
                        "jsonrpc": "2.0",
                        "id": message["id"],
                        "error": {"code": code, "message": text},
                    }),
                };
                let mut out = stdout().lock();
                let _ = writeln!(out, "{answer}").and_then(|()| out.flush());
            });
        }
    });
}

fn handle(message: &Value) -> Result<Value, (i32, String)> {
    let params = &message["params"];
    match message["method"].as_str().unwrap_or_default() {
        "initialize" => {
            let wanted = params["protocolVersion"].as_str().unwrap_or_default();
            let version = VERSIONS
                .iter()
                .find(|v| **v == wanted)
                .unwrap_or(&VERSIONS[0]);
            Ok(json!({
                "protocolVersion": version,
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "crafter", "version": env!("CARGO_PKG_VERSION")},
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => match send(Ask::Tools) {
            Reply::Done(tools) => Ok(json!({"tools": tools})),
            other => Err((-32603, reason(other))),
        },
        "tools/call" => {
            let tool = params["name"].as_str().unwrap_or_default().to_owned();
            let input = params["arguments"].clone();
            let (text, is_error) = match send(Ask::Call { tool, input }) {
                Reply::Done(Value::String(text)) => (text, false),
                Reply::Done(value) => (value.to_string(), false),
                other => (reason(other), true),
            };
            Ok(json!({"content": [{"type": "text", "text": text}], "isError": is_error}))
        }
        _ => Err((-32601, "Crafter does not know this method.".into())),
    }
}

fn send(ask_: Ask) -> Reply {
    let (Ok(pipe), Ok(token)) = (std::env::var(PIPE), std::env::var(TOKEN)) else {
        return Reply::Failed("This is not a session of Crafter.".into());
    };
    ask(&pipe, &Request { token, ask: ask_ })
        .unwrap_or_else(|_| Reply::Failed("Crafter does not answer.".into()))
}

fn reason(reply: Reply) -> String {
    match reply {
        Reply::Deny(reason) | Reply::Failed(reason) => reason,
        _ => "Crafter gave no answer.".into(),
    }
}
