//! How long an agent waits for one permission decision (build spec, section 32.2): starting
//! `crafter-hook`, the pipe, and the real rules. Build the release programs first.
//! `cargo test -p crafter-tests --test hook_speed -- --ignored --nocapture`.

#![allow(clippy::unwrap_used)] // A failure here should fail the test.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crafter_bridge::agents::{Answer, Ask, PIPE, Reply, Request, TOKEN, serve};
use crafter_core::board::Board;
use crafter_core::bus::EventBus;
use crafter_core::clock::SystemClock;
use crafter_core::event::Zone;
use crafter_core::ids::AgentId;
use crafter_core::zones::ZonesCommand;
use crafter_permissions::{Asker, Gate, Place, Session, ShellPolicy};
use serde_json::json;

struct Rules(Gate, Session);

#[async_trait::async_trait]
impl Answer for Rules {
    async fn answer(&self, request: Request) -> Reply {
        let Ask::Tool {
            name, input, cwd, ..
        } = request.ask
        else {
            return Reply::Allow;
        };
        match self.0.tool(&self.1, &name, &input, &cwd).await {
            Ok(()) => Reply::Allow,
            Err(reason) => Reply::Deny(reason),
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "measures time"]
async fn a_decision_is_quick() {
    let hook = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/release/crafter-hook.exe");
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    std::fs::create_dir(&work).unwrap();
    std::fs::write(work.join("a.txt"), "a").unwrap();
    let (clock, path) = (Arc::new(SystemClock), work.display().to_string());
    let bus = Arc::new(EventBus::new(clock.clone(), 16));
    let (rules, grants) = (dir.path().join("p.json"), dir.path().join("g.json"));
    let gate = Gate::open(rules, grants, &[], clock, Arc::new(Board::new(bus)));
    let zone = Zone::Green;
    let rule = ZonesCommand::SetRule {
        path: path.clone(),
        zone,
    };
    gate.handle(rule).unwrap();
    let session = Session {
        who: Asker {
            agent: AgentId("builder-1".into()),
            role: "builder".into(),
            run: None,
        },
        base: Place::resolve(&path, None).unwrap(),
        tools: vec!["Read".into()],
        shell: ShellPolicy::Off,
        scope: None,
    };
    let pipe = serve(Arc::new(Rules(gate, session))).unwrap();
    let question = json!({"hook_event_name": "PreToolUse", "tool_name": "Read", "cwd": path,
        "tool_use_id": "1", "tool_input": {"file_path": work.join("a.txt")}})
    .to_string();

    let times = tokio::task::spawn_blocking(move || {
        let mut times: Vec<Duration> = (0..200)
            .map(|_| {
                let start = Instant::now();
                let mut hook = Command::new(&hook)
                    .env(PIPE, &pipe)
                    .env(TOKEN, "token")
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .spawn()
                    .unwrap();
                let mut stdin = hook.stdin.take().unwrap();
                stdin.write_all(question.as_bytes()).unwrap();
                drop(stdin);
                let answer = hook.wait_with_output().unwrap().stdout;
                let time = start.elapsed();
                let answer = String::from_utf8(answer).unwrap();
                assert!(answer.contains(r#""allow""#), "{answer}");
                time
            })
            .collect();
        times.sort();
        times
    });
    let times = times.await.unwrap();
    println!(
        "median {:?}, p95 {:?}, longest {:?}",
        times[100], times[190], times[199]
    );
    assert!(times[190] < Duration::from_millis(60));
}
