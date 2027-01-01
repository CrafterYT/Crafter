//! The locks, tried with the real Claude Code (build spec, sections 23.8 and 35.4). The model
//! is a stand-in on this PC, so this needs Claude Code but no sign-in.
//! Run with `CRAFTER_REAL_CLAUDE=1 cargo test -p crafter-tests --test real_claude -- --ignored`.

#![allow(clippy::unwrap_used)] // A failure here should fail the test.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crafter_bridge::agents::{Answer, Ask, Reply, Request, serve};
use crafter_core::redact::Redactor;
use crafter_runtime::claude_code::{Call, ClaudeCode, Options, Rehearsal, Route, Timeouts, find};
use crafter_runtime::{Access, ExecutionRuntime, RuntimeEvent, SessionSpec, StopOutcome};
use serde_json::json;

/// Refuses whatever mentions the secret, and writes down what was asked.
#[derive(Default)]
struct Guard(Mutex<Vec<String>>);

#[async_trait::async_trait]
impl Answer for Guard {
    async fn answer(&self, request: Request) -> Reply {
        assert_eq!(request.token, "token");
        match request.ask {
            Ask::Tool { name, input, .. } => {
                self.0.lock().unwrap().push(name.clone());
                match input.to_string().contains("secret") {
                    true => Reply::Deny("Locked by the test.".into()),
                    false => Reply::Allow,
                }
            }
            Ask::Done { name, ok, .. } => {
                self.0.lock().unwrap().push(format!("{name} done {ok}"));
                Reply::Allow
            }
            Ask::Tools => Reply::Done(json!([{"name": "crafter_find", "description": "Find",
                "inputSchema": {"type": "object"}}])),
            Ask::Call { tool, .. } => Reply::Done(format!("{tool} says hi").into()),
        }
    }
}

fn helpers() -> PathBuf {
    let test = std::env::current_exe().unwrap();
    let debug = test
        .ancestors()
        .find(|folder| folder.join("crafter-hook.exe").is_file());
    debug
        .expect("build crafter-hook and crafter-mcp first")
        .to_owned()
}

fn claude(dir: &Path, route: Route) -> ClaudeCode {
    let options = Options {
        program: find().expect("Claude Code is installed"),
        helpers: helpers(),
        sessions: dir.join("sessions"),
        route,
        timeouts: Timeouts {
            start: Duration::from_secs(60),
            idle: Duration::from_secs(60),
        },
        max_line: 1 << 20,
        max_output: 50 << 20,
    };
    ClaudeCode::new(options, Arc::new(Redactor::new([])))
}

fn spec(dir: &Path, pipe: String) -> SessionSpec {
    SessionSpec {
        role: "test".into(),
        cwd: dir.join("work"),
        prompt: "Go.".into(),
        tools: ["Read", "Grep", "Write", "Bash"].map(str::to_owned).into(),
        access: Access {
            secrets: Vec::new(),
            pipe,
            token: "token".into(),
        },
        ..SessionSpec::default()
    }
}

async fn all(runtime: &ClaudeCode, spec: SessionSpec) -> Vec<RuntimeEvent> {
    let handle = runtime.start(spec).await.unwrap();
    let mut stream = runtime.events(&handle);
    let mut events = Vec::new();
    while let Some(event) = std::future::poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
        events.push(event);
    }
    events
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Claude Code"]
async fn the_hook_decides_about_every_tool() {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(work.join("open.txt"), "OPEN-TEXT").unwrap();
    std::fs::write(work.join("secret.txt"), "LOCKED-TEXT").unwrap();
    let guard = Arc::new(Guard::default());
    let pipe = serve(guard.clone()).unwrap();
    let rehearsal = Rehearsal::new(vec![
        Call::new("Read", json!({"file_path": work.join("open.txt")})),
        Call::new("Read", json!({"file_path": work.join("secret.txt")})),
        Call::new("Bash", json!({"command": "cat secret.txt"})),
        Call::new(
            "Write",
            json!({"file_path": work.join("new.txt"), "content": "written"}),
        ),
        Call::new("mcp__crafter__crafter_find", json!({"query": "x"})),
    ])
    .await
    .unwrap();
    let runtime = claude(dir.path(), rehearsal.route());
    let events = all(&runtime, spec(dir.path(), pipe)).await;
    let asked = guard.0.lock().unwrap().clone();
    println!("{asked:?}\n{events:#?}");
    let results: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            RuntimeEvent::ToolResult { ok, output, .. } => Some((*ok, output.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(
        results.iter().map(|r| r.0).collect::<Vec<_>>(),
        [true, false, false, true, true]
    );
    assert!(results[0].1.contains("OPEN-TEXT"));
    assert!(results[1].1.contains("Locked by the test."));
    assert!(results[4].1.contains("says hi"));
    assert!(!format!("{events:?}").contains("LOCKED-TEXT"));
    assert_eq!(
        std::fs::read_to_string(work.join("new.txt")).unwrap(),
        "written"
    );
    assert!(matches!(events.last(), Some(RuntimeEvent::Finished { .. })));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Claude Code"]
async fn without_crafter_nothing_runs() {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(work.join("open.txt"), "OPEN-TEXT").unwrap();
    let rehearsal = Rehearsal::new(vec![Call::new(
        "Read",
        json!({"file_path": work.join("open.txt")}),
    )])
    .await
    .unwrap();
    let runtime = claude(dir.path(), rehearsal.route());
    let events = all(
        &runtime,
        spec(dir.path(), r"\\.\pipe\crafter-agents-gone".into()),
    )
    .await;
    println!("{events:#?}");
    assert!(!format!("{events:?}").contains("OPEN-TEXT"));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Claude Code"]
async fn a_session_takes_more_turns_and_can_be_stopped() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("work")).unwrap();
    let pipe = serve(Arc::new(Guard::default())).unwrap();
    let rehearsal = Rehearsal::new(vec![Call::new(
        "Bash",
        json!({"command": "ping -n 60 127.0.0.1"}),
    )])
    .await
    .unwrap();
    let runtime = claude(dir.path(), rehearsal.route());
    let mut spec = spec(dir.path(), pipe);
    spec.keep_open = true;
    let handle = runtime.start(spec).await.unwrap();
    let mut stream = runtime.events(&handle);
    // The command runs, so there is something to end.
    loop {
        let event = std::future::poll_fn(|cx| stream.as_mut().poll_next(cx)).await;
        if matches!(event.unwrap(), RuntimeEvent::ToolCall { .. }) {
            break;
        }
    }
    tokio::time::sleep(Duration::from_secs(2)).await;
    let before = std::time::Instant::now();
    let outcome = runtime.stop(&handle, Duration::from_secs(1)).await;
    println!("{outcome:?} after {:?}", before.elapsed());
    assert_ne!(outcome, StopOutcome::AlreadyExited);
}
