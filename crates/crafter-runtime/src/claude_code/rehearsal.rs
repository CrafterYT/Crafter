//! A stand-in for the model, on this PC only. The self-test lets the real Claude Code talk to
//! it, so that the locks are tried without a sign-in, without tokens and with the same tool
//! calls every time. It answers on the loopback address while it exists, and nowhere else.

use std::io;
use std::sync::Arc;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

use super::adapter::Route;

/// No real request is near this.
const MAX_BODY: usize = 32 << 20;
/// Models with such a name refuse everything, as a gateway does at its limit.
const RESTING: &str = "resting";

pub struct Rehearsal {
    address: String,
    server: JoinHandle<()>,
}

/// The tool calls the stand-in makes, one after another.
#[derive(Debug, Clone)]
pub struct Call {
    pub tool: String,
    pub input: Value,
}

impl Call {
    pub fn new(tool: &str, input: Value) -> Self {
        Self {
            tool: tool.into(),
            input,
        }
    }
}

impl Rehearsal {
    pub async fn new(calls: Vec<Call>) -> io::Result<Self> {
        Self::cast(vec![(String::new(), calls)]).await
    }

    /// Several sessions with calls of their own. Each part is known by words in the
    /// instructions of its session.
    pub async fn cast(parts: Vec<(String, Vec<Call>)>) -> io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let address = format!("http://{}", listener.local_addr()?);
        let parts = Arc::new(parts);
        let server = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let parts = Arc::clone(&parts);
                tokio::spawn(async move {
                    if let Err(error) = answer(stream, &parts).await {
                        tracing::debug!(%error, "rehearsal request failed");
                    }
                });
            }
        });
        Ok(Self { address, server })
    }

    /// What Claude Code needs to talk to it. The key is made up.
    pub fn route(&self) -> Route {
        [
            ("ANTHROPIC_BASE_URL", self.address.as_str()),
            ("ANTHROPIC_AUTH_TOKEN", "rehearsal"),
            ("ANTHROPIC_MODEL", "claude-rehearsal"),
            ("ANTHROPIC_SMALL_FAST_MODEL", "claude-rehearsal"),
            ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1"),
        ]
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .to_vec()
        .into()
    }
}

impl Drop for Rehearsal {
    fn drop(&mut self) {
        self.server.abort();
    }
}

async fn answer(stream: TcpStream, parts: &[(String, Vec<Call>)]) -> io::Result<()> {
    let mut stream = BufReader::new(stream);
    let mut line = String::new();
    stream.read_line(&mut line).await?;
    let is_message = line.starts_with("POST /v1/messages") && !line.contains("count_tokens");
    let mut length = 0;
    loop {
        line.clear();
        if stream.read_line(&mut line).await? <= 2 {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0; std::cmp::min(length, MAX_BODY)];
    stream.read_exact(&mut body).await?;
    let request: Value = serde_json::from_slice(&body).unwrap_or_default();
    let mut status = "200 OK";
    let is_resting = |request: &Value| {
        let model = request["model"].as_str();
        model.is_some_and(|model| model.starts_with(RESTING))
    };
    let (kind, text) = if is_message && is_resting(&request) {
        status = "400 Bad Request";
        let error = json!({"type": "invalid_request_error",
            "message": "No target in combo supports tool calling"});
        (
            "application/json",
            json!({"type": "error", "error": error}).to_string(),
        )
    } else if !is_message {
        ("application/json", json!({"input_tokens": 1}).to_string())
    } else {
        let told = request["system"].to_string();
        let part = parts.iter().find(|(words, _)| told.contains(words));
        let calls = part.map(|(_, calls)| calls.as_slice());
        let block = next(&request, calls.unwrap_or_default());
        if request["stream"] == true {
            ("text/event-stream", events(&block))
        } else {
            ("application/json", message(json!([block])).to_string())
        }
    };
    let head = format!(
        "HTTP/1.1 {status}\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        text.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(text.as_bytes()).await?;
    stream.shutdown().await
}

/// The next call is known by the number of results that are in the conversation already.
fn next(request: &Value, calls: &[Call]) -> Value {
    let has_tools = request["tools"]
        .as_array()
        .is_some_and(|tools| !tools.is_empty());
    let messages = request["messages"].as_array().into_iter().flatten();
    let results = messages
        .flat_map(|message| message["content"].as_array().into_iter().flatten())
        .filter(|block| block["type"] == "tool_result")
        .count();
    match calls.get(results).filter(|_| has_tools) {
        Some(call) => json!({
            "type": "tool_use",
            "id": format!("toolu_rehearsal_{results}"),
            "name": call.tool,
            "input": call.input,
        }),
        None => json!({"type": "text", "text": "Rehearsal done."}),
    }
}

fn message(content: Value) -> Value {
    json!({
        "id": "msg_rehearsal",
        "type": "message",
        "role": "assistant",
        "model": "claude-rehearsal",
        "content": content,
        "stop_reason": Value::Null,
        "stop_sequence": Value::Null,
        "usage": {"input_tokens": 1, "output_tokens": 1},
    })
}

fn events(block: &Value) -> String {
    let is_call = block["type"] == "tool_use";
    let (mut start, delta) = (
        block.clone(),
        match is_call {
            true => json!({"type": "input_json_delta", "partial_json": block["input"].to_string()}),
            false => json!({"type": "text_delta", "text": block["text"]}),
        },
    );
    match is_call {
        true => start["input"] = json!({}),
        false => start["text"] = "".into(),
    }
    let reason = if is_call { "tool_use" } else { "end_turn" };
    [
        json!({"type": "message_start", "message": message(json!([]))}),
        json!({"type": "content_block_start", "index": 0, "content_block": start}),
        json!({"type": "content_block_delta", "index": 0, "delta": delta}),
        json!({"type": "content_block_stop", "index": 0}),
        json!({"type": "message_delta", "delta": {"stop_reason": reason, "stop_sequence": Value::Null},
            "usage": {"output_tokens": 1}}),
        json!({"type": "message_stop"}),
    ]
    .iter()
    .map(|event| format!("event: {}\ndata: {event}\n\n", event["type"].as_str().unwrap_or_default()))
    .collect()
}
