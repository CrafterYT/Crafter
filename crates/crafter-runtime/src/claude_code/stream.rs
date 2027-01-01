//! Reads the lines of `--output-format stream-json`.

use crafter_core::ErrorClass;
use serde_json::Value;

use crate::RuntimeEvent;

/// How much of what a tool returned goes to the Terminal view. The log keeps all of it.
const MAX_OUTPUT: usize = 64 * 1024;

#[derive(Debug, Default)]
pub(super) struct Parser {
    session: Option<String>,
    /// Why the last answer failed, from the message before the result.
    failure: Option<String>,
}

impl Parser {
    pub(super) fn read(&mut self, line: &str) -> Vec<RuntimeEvent> {
        // Claude Code can print a plain warning in between.
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            return Vec::new();
        };
        let mut events = Vec::new();
        // What happens inside a sub-agent belongs to the tool call that started it.
        if message["parent_tool_use_id"].is_string() {
            return events;
        }
        if let Some(id) = message["session_id"].as_str()
            && self.session.as_deref() != Some(id)
        {
            self.session = Some(id.to_owned());
            events.push(RuntimeEvent::SessionId(id.to_owned()));
        }
        match message["type"].as_str().unwrap_or_default() {
            "system" if message["subtype"] == "init" => events.push(ready(&message)),
            "stream_event" => {
                let delta = &message["event"]["delta"];
                if delta["type"] == "text_delta" {
                    events.push(RuntimeEvent::TextDelta(text(&delta["text"])));
                }
            }
            "assistant" => {
                if let Some(error) = message["error"].as_str() {
                    self.failure = Some(error.to_owned());
                    return events;
                }
                events.extend(blocks(&message).filter_map(said));
            }
            "user" => events.extend(blocks(&message).filter_map(returned)),
            "result" => self.finish(&message, &mut events),
            _ => {}
        }
        events
    }

    fn finish(&mut self, message: &Value, events: &mut Vec<RuntimeEvent>) {
        let usage = &message["usage"];
        let count =
            |names: &[&str]| -> u64 { names.iter().filter_map(|name| usage[*name].as_u64()).sum() };
        events.push(RuntimeEvent::Usage {
            input_tokens: count(&[
                "input_tokens",
                "cache_creation_input_tokens",
                "cache_read_input_tokens",
            ]),
            output_tokens: count(&["output_tokens"]),
        });
        let failure = self.failure.take();
        let subtype = message["subtype"].as_str().unwrap_or_default();
        if message["is_error"] != true && subtype == "success" {
            events.push(RuntimeEvent::Finished {
                result: text(&message["result"]),
            });
            return;
        }
        let errors = message["errors"].as_array().into_iter().flatten();
        let mut said: Vec<_> = errors.filter_map(Value::as_str).collect();
        said.extend(message["result"].as_str().filter(|text| !text.is_empty()));
        let said = said.join("\n");
        let status = message["api_error_status"].as_u64();
        let kind = failure.as_deref().unwrap_or(subtype);
        let class = class(kind, status);
        events.push(RuntimeEvent::Failed {
            class,
            message: if said.is_empty() {
                kind.to_owned()
            } else {
                said
            },
        });
    }
}

fn class(kind: &str, status: Option<u64>) -> ErrorClass {
    match (kind, status) {
        ("authentication_failed" | "oauth_org_not_allowed" | "account_on_hold", _)
        | (_, Some(401 | 403)) => ErrorClass::AuthenticationFailure,
        ("error_max_turns" | "error_max_budget_usd", _) => ErrorClass::ResourceExhausted,
        ("error_max_structured_output_retries", _) => ErrorClass::InvalidOutput,
        ("error_during_execution" | "max_output_tokens", None) => ErrorClass::AgentFailure,
        _ => ErrorClass::ProviderFailure,
    }
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn blocks(message: &Value) -> impl Iterator<Item = &Value> {
    message["message"]["content"]
        .as_array()
        .into_iter()
        .flatten()
}

fn ready(message: &Value) -> RuntimeEvent {
    let list = |name: &str| message[name].as_array().into_iter().flatten();
    RuntimeEvent::Ready {
        tools: list("tools").map(text).collect(),
        failed_servers: list("mcp_servers")
            // A server that is still starting is `pending`.
            .filter(|server| server["status"] == "failed")
            .map(|server| text(&server["name"]))
            .collect(),
    }
}

fn said(block: &Value) -> Option<RuntimeEvent> {
    match block["type"].as_str()? {
        "text" => Some(RuntimeEvent::Text(text(&block["text"]))),
        "tool_use" => Some(RuntimeEvent::ToolCall {
            id: text(&block["id"]),
            tool: text(&block["name"]),
            input: block["input"].clone(),
        }),
        _ => None,
    }
}

fn returned(block: &Value) -> Option<RuntimeEvent> {
    if block["type"] != "tool_result" {
        return None;
    }
    let mut output = match &block["content"] {
        Value::String(text) => text.clone(),
        Value::Array(parts) => {
            let texts = parts.iter().filter_map(|part| part["text"].as_str());
            texts.collect::<Vec<_>>().join("\n")
        }
        _ => String::new(),
    };
    if output.len() > MAX_OUTPUT {
        output.truncate(output.floor_char_boundary(MAX_OUTPUT));
        output.push_str("\n… (the session's log has the rest)");
    }
    Some(RuntimeEvent::ToolResult {
        id: text(&block["tool_use_id"]),
        ok: block["is_error"] != true,
        output,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn read(lines: &[Value]) -> Vec<RuntimeEvent> {
        let mut parser = Parser::default();
        lines
            .iter()
            .flat_map(|line| parser.read(&line.to_string()))
            .collect()
    }

    #[test]
    fn a_session_is_read_line_by_line() {
        let events = read(&[
            json!({"type": "system", "subtype": "init", "session_id": "s1", "tools": ["Read"],
                "mcp_servers": [{"name": "crafter", "status": "failed"}]}),
            json!({"type": "stream_event", "session_id": "s1", "event": {"type": "content_block_delta",
                "delta": {"type": "text_delta", "text": "Hel"}}}),
            json!({"type": "assistant", "session_id": "s1", "message": {"content": [
                {"type": "thinking", "thinking": "hm"},
                {"type": "text", "text": "Hello"},
                {"type": "tool_use", "id": "t1", "name": "Read", "input": {"file_path": "a"}}]}}),
            json!({"type": "assistant", "parent_tool_use_id": "t0", "message": {"content": [
                {"type": "text", "text": "inside"}]}}),
            json!({"type": "user", "message": {"content": [
                {"type": "tool_result", "tool_use_id": "t1", "is_error": true,
                    "content": [{"type": "text", "text": "no"}]}]}}),
            json!({"type": "something_new"}),
            json!({"type": "result", "subtype": "success", "is_error": false, "result": "Done",
                "usage": {"input_tokens": 3, "cache_read_input_tokens": 4, "output_tokens": 5}}),
        ]);
        assert_eq!(
            events,
            [
                RuntimeEvent::SessionId("s1".into()),
                RuntimeEvent::Ready {
                    tools: vec!["Read".into()],
                    failed_servers: vec!["crafter".into()],
                },
                RuntimeEvent::TextDelta("Hel".into()),
                RuntimeEvent::Text("Hello".into()),
                RuntimeEvent::ToolCall {
                    id: "t1".into(),
                    tool: "Read".into(),
                    input: json!({"file_path": "a"}),
                },
                RuntimeEvent::ToolResult {
                    id: "t1".into(),
                    ok: false,
                    output: "no".into(),
                },
                RuntimeEvent::Usage {
                    input_tokens: 7,
                    output_tokens: 5,
                },
                RuntimeEvent::Finished {
                    result: "Done".into(),
                },
            ]
        );
    }

    #[test]
    fn failures_get_their_class() {
        let failed = |error: Value, result: Value| {
            let events = read(&[
                json!({"type": "assistant", "error": error, "message": {}}),
                result,
            ]);
            match events.last() {
                Some(RuntimeEvent::Failed { class, message }) => (*class, message.clone()),
                other => panic!("{other:?}"),
            }
        };
        // A failed request still says `success`.
        let result = json!({"type": "result", "subtype": "success", "is_error": true,
            "result": "Please run /login"});
        let (class, message) = failed("authentication_failed".into(), result.clone());
        assert_eq!(class, ErrorClass::AuthenticationFailure);
        assert_eq!(message, "Please run /login");
        assert_eq!(
            failed("overloaded".into(), result).0,
            ErrorClass::ProviderFailure
        );
        let result = json!({"type": "result", "subtype": "error_max_turns", "is_error": true});
        assert_eq!(failed(Value::Null, result).0, ErrorClass::ResourceExhausted);
    }

    #[test]
    fn text_that_is_no_message_is_skipped() {
        assert!(Parser::default().read("warning: something").is_empty());
        assert!(Parser::default().read("[1, 2]").is_empty());
    }
}
