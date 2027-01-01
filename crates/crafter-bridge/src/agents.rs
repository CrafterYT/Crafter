//! The pipe between Crafter and the two small programs that Claude Code starts,
//! `crafter-hook` and `crafter-mcp` (build spec, sections 9.4 and 9.5).
//!
//! Only the same Windows user can open the pipe, and every request needs the token of a
//! session that is running. The requests below are all there is: nothing here can approve,
//! change a zone, a grant or a setting, or start or stop anything.

#![allow(unsafe_code)]

use std::ffi::c_void;
use std::fs::OpenOptions;
use std::io::{self, BufRead, BufReader, Write};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::{NamedPipeServer, PipeMode, ServerOptions};
use windows::Win32::Foundation::ERROR_PIPE_BUSY;
use windows::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};

use crate::security::OnlyMe;

/// The environment of a session, for the two programs.
pub const PIPE: &str = "CRAFTER_PIPE";
pub const TOKEN: &str = "CRAFTER_SESSION_TOKEN";

/// Longer texts in a tool's input are cut before they are sent. Paths and commands fit.
pub const MAX_TEXT: usize = 16 * 1024;
const MAX_MESSAGE: u64 = 1024 * 1024;
const PATIENCE: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "ask")]
pub enum Ask {
    /// May this tool run? The answer can take as long as the user does.
    Tool {
        name: String,
        input: Value,
        cwd: String,
        use_id: String,
    },
    /// A tool has run. Never carries what it returned.
    Done {
        name: String,
        use_id: String,
        ok: bool,
        ms: u64,
    },
    /// Which Crafter tools does this session have?
    Tools,
    /// Uses one of them.
    Call { tool: String, input: Value },
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Request {
    pub token: String,
    #[serde(flatten)]
    pub ask: Ask,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "answer", content = "value")]
pub enum Reply {
    Allow,
    Deny(String),
    /// The answer to everything that is not a question about permission.
    Done(Value),
    Failed(String),
}

#[async_trait::async_trait]
pub trait Answer: Send + Sync + 'static {
    /// Dropped when the program that asked goes away.
    async fn answer(&self, request: Request) -> Reply;
}

/// 256 random bits from Windows, as text.
pub fn secret() -> io::Result<String> {
    let mut bytes = [0; 32];
    // SAFETY: the buffer is ours and Windows knows its length.
    unsafe { BCryptGenRandom(None, &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }.ok()?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Serves a new pipe until the runtime ends. Returns its name.
pub fn serve(answers: Arc<dyn Answer>) -> io::Result<String> {
    let name = format!(r"\\.\pipe\crafter-agents-{}", secret()?);
    let mut waiting = open(&name, true)?;
    let served = name.clone();
    tokio::spawn(async move {
        loop {
            if let Err(error) = waiting.connect().await {
                tracing::warn!(%error, "an agent's program could not connect");
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            // The next one has to be there before this one is served.
            let next = loop {
                match open(&served, false) {
                    Ok(next) => break next,
                    Err(error) => {
                        tracing::error!(%error, "no new pipe for the agents");
                        tokio::time::sleep(Duration::from_millis(200)).await;
                    }
                }
            };
            let pipe = std::mem::replace(&mut waiting, next);
            tokio::spawn(talk(pipe, Arc::clone(&answers)));
        }
    });
    Ok(name)
}

fn open(name: &str, first: bool) -> io::Result<NamedPipeServer> {
    let security = OnlyMe::new()?;
    let mut attributes = security.attributes();
    let mut options = ServerOptions::new();
    options
        .pipe_mode(PipeMode::Byte)
        .reject_remote_clients(true)
        .first_pipe_instance(first);
    // SAFETY: the pointer is to security attributes that live until the call returns.
    unsafe {
        options.create_with_security_attributes_raw(name, (&raw mut attributes).cast::<c_void>())
    }
}

/// One question, one answer. Everything unclear is a "no".
async fn talk(pipe: NamedPipeServer, answers: Arc<dyn Answer>) {
    let (read, mut write) = tokio::io::split(pipe);
    let mut read = tokio::io::BufReader::new(read);
    let mut line = Vec::new();
    let mut limited = (&mut read).take(MAX_MESSAGE);
    let asked = tokio::time::timeout(PATIENCE, limited.read_until(b'\n', &mut line));
    if !matches!(asked.await, Ok(Ok(1..))) {
        return;
    }
    let reply = match serde_json::from_slice(&line) {
        Ok(request) => {
            let mut rest = [0];
            tokio::select! {
                reply = answers.answer(request) => reply,
                // The program ended, so nobody waits for the answer any more.
                _ = read.read(&mut rest) => return,
            }
        }
        Err(_) => Reply::Deny("Crafter did not understand the question.".into()),
    };
    if let Ok(mut text) = serde_json::to_vec(&reply) {
        text.push(b'\n');
        // Without this the pipe can close before the other side has read.
        if write.write_all(&text).await.is_ok() {
            let _ = tokio::time::timeout(PATIENCE, read.read(&mut [0])).await;
        }
    }
}

/// Asks Crafter and waits for the answer. For `crafter-hook` and `crafter-mcp`.
pub fn ask(pipe: &str, request: &Request) -> io::Result<Reply> {
    let deadline = Instant::now() + PATIENCE;
    let mut pipe = loop {
        match OpenOptions::new().read(true).write(true).open(pipe) {
            Ok(pipe) => break pipe,
            Err(error)
                if error.raw_os_error() == Some(ERROR_PIPE_BUSY.0 as i32)
                    && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(error) => return Err(error),
        }
    };
    let mut text = serde_json::to_vec(request)?;
    text.push(b'\n');
    pipe.write_all(&text)?;
    let mut line = String::new();
    BufReader::new(pipe).read_line(&mut line)?;
    Ok(serde_json::from_str(&line)?)
}

/// Cuts long texts, so that a big file never travels through the pipe.
pub fn shorten(value: &mut Value) {
    match value {
        Value::String(text) if text.len() > MAX_TEXT => {
            text.truncate(text.floor_char_boundary(MAX_TEXT));
            text.push('…');
        }
        Value::Array(items) => items.iter_mut().for_each(shorten),
        Value::Object(fields) => fields.values_mut().for_each(shorten),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Echo;

    #[async_trait::async_trait]
    impl Answer for Echo {
        async fn answer(&self, request: Request) -> Reply {
            match request.ask {
                _ if request.token != "right" => Reply::Deny("Who are you?".into()),
                Ask::Call { input, .. } => Reply::Done(input),
                Ask::Tool { name, .. } if name == "Slow" => {
                    tokio::time::sleep(Duration::from_millis(300)).await;
                    Reply::Allow
                }
                _ => Reply::Failed("no".into()),
            }
        }
    }

    fn call(token: &str, input: Value) -> Request {
        Request {
            token: token.into(),
            ask: Ask::Call {
                tool: "echo".into(),
                input,
            },
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn many_programs_can_ask_at_once() {
        let pipe = serve(Arc::new(Echo)).unwrap();
        let slow = Request {
            token: "right".into(),
            ask: Ask::Tool {
                name: "Slow".into(),
                input: Value::Null,
                cwd: String::new(),
                use_id: String::new(),
            },
        };
        let asks: Vec<_> = (0..20)
            .map(|n| {
                let pipe = pipe.clone();
                tokio::task::spawn_blocking(move || ask(&pipe, &call("right", n.into())).unwrap())
            })
            .collect();
        let other = pipe.clone();
        let slow = tokio::task::spawn_blocking(move || ask(&other, &slow).unwrap());
        for (n, asked) in asks.into_iter().enumerate() {
            assert_eq!(asked.await.unwrap(), Reply::Done(n.into()));
        }
        assert_eq!(slow.await.unwrap(), Reply::Allow);

        let wrong = pipe.clone();
        let reply = tokio::task::spawn_blocking(move || ask(&wrong, &call("wrong", 1.into())));
        assert!(matches!(reply.await.unwrap().unwrap(), Reply::Deny(_)));
        // Nonsense gets a "no", and the pipe goes on.
        let reply = tokio::task::spawn_blocking(move || {
            let mut file = OpenOptions::new()
                .read(true)
                .write(true)
                .open(&pipe)
                .unwrap();
            file.write_all(b"{\"ask\":\"approve\"}\n").unwrap();
            let mut line = String::new();
            BufReader::new(file).read_line(&mut line).unwrap();
            line
        });
        assert!(reply.await.unwrap().contains("deny"));
    }

    #[test]
    fn nobody_there_is_an_error() {
        assert!(ask(r"\\.\pipe\crafter-agents-none", &call("", Value::Null)).is_err());
        assert_ne!(secret().unwrap(), secret().unwrap());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn nonsense_and_commands_get_nothing() {
        let name = serve(Arc::new(Echo)).unwrap();
        let say = |mut bytes: Vec<u8>| {
            let name = name.clone();
            bytes.push(b'\n');
            tokio::task::spawn_blocking(move || {
                let mut pipe = loop {
                    match OpenOptions::new().read(true).write(true).open(&name) {
                        Ok(pipe) => break pipe,
                        Err(_) => std::thread::sleep(Duration::from_millis(5)),
                    }
                };
                let _ = pipe.write_all(&bytes);
                let mut line = String::new();
                let _ = BufReader::new(pipe).read_line(&mut line);
                line
            })
        };
        let refused = |line: &str| line.is_empty() || line.contains("did not understand");
        // What the user can do in the window has no words here.
        for ask in [
            "approve", "set-zone", "grant", "halt", "resume", "set", "classify",
        ] {
            let text = serde_json::json!({"token": "right", "ask": ask, "id": "1"});
            let line = say(text.to_string().into_bytes()).await.unwrap();
            assert!(line.contains("did not understand"), "{ask}: {line}");
        }
        // The same every time, so that a failure can be repeated.
        let mut seed = 0x2545_f491_u32;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed.to_le_bytes()[0]
        };
        for length in 0..60 {
            let bytes = (0..length * 7).map(|_| next()).collect();
            let line = say(bytes).await.unwrap();
            assert!(refused(&line), "{line}");
        }
        let line = say(vec![b'{'; MAX_MESSAGE as usize + 10]).await.unwrap();
        assert!(refused(&line), "{line}");
        let good = serde_json::to_vec(&call("right", 7.into())).unwrap();
        assert!(say(good).await.unwrap().contains('7'));
    }

    #[test]
    fn long_texts_are_cut() {
        let mut value = serde_json::json!({"content": "ü".repeat(MAX_TEXT), "path": "a"});
        shorten(&mut value);
        assert!(value["content"].as_str().unwrap().len() <= MAX_TEXT + 3);
        assert_eq!(value["path"], "a");
    }
}
