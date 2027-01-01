use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use crafter_core::board::Board;
use crafter_core::bus::EventBus;
use crafter_core::clock::SystemClock;
use crafter_core::event::{AgentState, ChatMessage, Fields, MessageKind, Zone};
use crafter_core::facade::Control;
use crafter_core::ids::{AgentId, SessionId};
use crafter_core::model::{EffortLevel, EffortStatus};
use crafter_core::states::RunState;
use crafter_core::{ErrorClass, Result};
use crafter_memory::{Learned, Lesson, Note};
use crafter_runtime::RuntimeEvent;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::king::Found;
use crate::{
    Choice, Duty, King, Limits, LoopLimits, Office, Outcome, Playbook, Project, load_roles,
};

/// What one session does: tools of Claude Code with their success, then what it hands in.
#[derive(Clone, Default)]
struct Act {
    role: &'static str,
    tools: Vec<(&'static str, Value, bool)>,
    hands_in: Option<(&'static str, Value)>,
    lessons: Vec<Value>,
    /// Never ends by itself.
    hangs: bool,
    breaks: Option<ErrorClass>,
}

#[derive(Default)]
struct Books {
    acts: VecDeque<Act>,
    prompts: Vec<(String, String)>,
    notes: BTreeMap<String, String>,
    running: usize,
    most: usize,
    stopped: usize,
    refused: Vec<String>,
    lessons: Vec<Lesson>,
    outcomes: Vec<Outcome>,
}

struct Pretend {
    books: Arc<Mutex<Books>>,
    king: OnceLock<King>,
    zone: Zone,
}

#[async_trait::async_trait]
impl Office for Pretend {
    async fn start(&self, duty: Duty) -> Result<(SessionId, mpsc::Receiver<RuntimeEvent>)> {
        let (sender, receiver) = mpsc::channel(50);
        let act = {
            let mut books = self.books.lock().unwrap();
            books.prompts.push((duty.role.clone(), duty.prompt.clone()));
            books.running += 1;
            books.most = books.most.max(books.running);
            let found = books.acts.iter().position(|act| act.role == duty.role);
            books
                .acts
                .remove(found.expect("an act for this role"))
                .unwrap()
        };
        assert_eq!(duty.scope.is_empty(), duty.role != "builder");
        let king = self.king.get().unwrap().clone();
        let books = self.books.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(10)).await;
            for ((tool, input, ok), n) in act.tools.into_iter().zip(0..) {
                if let Err(reason) = king.watch(&duty.agent, tool, &input).await {
                    books.lock().unwrap().refused.push(reason);
                    continue;
                }
                let (id, tool) = (format!("t{n}"), tool.to_owned());
                let call = RuntimeEvent::ToolCall {
                    id: id.clone(),
                    tool,
                    input,
                };
                let _ = sender.send(call).await;
                let output = String::new();
                let _ = sender
                    .send(RuntimeEvent::ToolResult { id, ok, output })
                    .await;
            }
            for lesson in act.lessons {
                king.call(&duty.agent, "crafter_lesson", &lesson)
                    .await
                    .unwrap()
                    .unwrap();
            }
            if let Some(class) = act.breaks {
                let message = "It broke.".into();
                let _ = sender.send(RuntimeEvent::Failed { class, message }).await;
                return;
            }
            if act.hangs {
                sender.closed().await;
                return;
            }
            if let Some((tool, input)) = act.hands_in {
                king.call(&duty.agent, tool, &input).await.unwrap().unwrap();
            }
            let usage = RuntimeEvent::Usage {
                input_tokens: 90,
                output_tokens: 10,
            };
            sender.send(usage).await.unwrap();
            let _ = sender
                .send(RuntimeEvent::Finished {
                    result: String::new(),
                })
                .await;
        });
        Ok((SessionId("s".into()), receiver))
    }

    async fn stop(&self, _: &SessionId) {
        let mut books = self.books.lock().unwrap();
        books.running -= 1;
        books.stopped += 1;
    }

    fn has_room(&self) -> bool {
        true
    }

    fn project(&self, _: Option<&Path>) -> Option<Project> {
        Some(Project {
            name: "Demo".into(),
            path: PathBuf::from(r"D:\Demo"),
            zone: self.zone,
        })
    }

    fn choice(&self, _: &AgentId) -> Choice {
        let requested = EffortLevel::Mid;
        Choice {
            model: None,
            effort: None,
            status: EffortStatus {
                requested,
                applied: None,
                note: None,
            },
            king_pick: false,
            by_user: false,
            label: "default".into(),
        }
    }

    async fn remember(&self, _: String, _: String) -> Option<Found> {
        None
    }

    async fn save(&self, path: String, note: Note) -> String {
        let text = format!("{}\n{}", note.text("status"), note.body);
        self.books.lock().unwrap().notes.insert(path.clone(), text);
        path
    }

    async fn learn(&self, lesson: Lesson) -> Option<Learned> {
        self.books.lock().unwrap().lessons.push(lesson);
        Some(Learned {
            path: "lesson.md".into(),
            seen: 1,
        })
    }

    async fn ended(&self, outcome: Outcome) {
        self.books.lock().unwrap().outcomes.push(outcome);
    }

    async fn append(&self, path: String, _: Note, text: String) {
        *self.books.lock().unwrap().notes.entry(path).or_default() += &text;
    }
}

struct Setup {
    books: Arc<Mutex<Books>>,
    board: Arc<Board>,
    king: King,
    dir: tempfile::TempDir,
}

fn setup(concurrent: usize, zone: Zone, acts: Vec<Act>) -> Setup {
    setup_in(tempfile::tempdir().unwrap(), concurrent, zone, acts)
}

fn setup_in(dir: tempfile::TempDir, concurrent: usize, zone: Zone, acts: Vec<Act>) -> Setup {
    let books = Arc::new(Mutex::new(Books {
        acts: acts.into(),
        ..Books::default()
    }));
    let office = Arc::new(Pretend {
        books: books.clone(),
        king: OnceLock::new(),
        zone,
    });
    let bus = Arc::new(EventBus::new(Arc::new(SystemClock), 1024));
    let board = Arc::new(Board::new(bus));
    let limits = Limits {
        concurrent,
        confirm_steps: 6,
        task_tokens: 100_000,
        task_time: Duration::from_secs(15),
        review_lines: 3,
        review_rounds: 2,
        loops: LoopLimits {
            max_identical: 3,
            window: 6,
            poll_budget: 5,
            max_calls_without_checkpoint: 80,
        },
        state: dir.path().join("king.json"),
    };
    let roles = load_roles("").unwrap();
    let king = King::new(
        office.clone(),
        board.clone(),
        Arc::new(SystemClock),
        roles,
        limits,
    );
    let _ = office.king.set(king.clone());
    Setup {
        books,
        board,
        king,
        dir,
    }
}

impl Setup {
    fn cards(&self) -> Vec<ChatMessage> {
        let mut all = Fields::new();
        self.board.load(&mut all);
        serde_json::from_value(all["messages"].clone()).unwrap()
    }

    fn card(&self, kind: MessageKind) -> Option<ChatMessage> {
        self.cards()
            .into_iter()
            .rev()
            .find(|card| card.kind == kind)
    }

    async fn until(&self, what: &str, is: impl Fn(&Self) -> bool) {
        for _ in 0..2000 {
            if is(self) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("never: {what}, {:#?}", self.cards());
    }

    /// Waits for a card with buttons and presses one.
    async fn press(&self, kind: MessageKind, action: &str) -> ChatMessage {
        let waits = |card: &ChatMessage| {
            let status = card.fields.get("status").and_then(Value::as_str);
            card.kind == kind && matches!(status, Some("pending" | "needs-you"))
        };
        self.until("a question", |s| s.cards().iter().any(waits))
            .await;
        // The card is there a moment before its answer is waited for.
        tokio::time::sleep(Duration::from_millis(10)).await;
        let card = self.cards().into_iter().find(waits).unwrap();
        self.king.act(&card.id, action).unwrap().unwrap();
        card
    }

    async fn end(&self) -> RunState {
        self.until("the end", |s| {
            s.board.run().is_some_and(|run| run.2.is_final())
        })
        .await;
        self.board.run().unwrap().2
    }

    fn note(&self, end: &str) -> String {
        let books = self.books.lock().unwrap();
        let found = books.notes.iter().find(|(path, _)| path.ends_with(end));
        found
            .unwrap_or_else(|| panic!("{end} in {:?}", books.notes.keys()))
            .1
            .clone()
    }
}

fn done(summary: &str) -> Option<(&'static str, Value)> {
    let result = json!({"status": "completed", "summary": summary});
    Some(("crafter_submit_result", result))
}

fn scout() -> Act {
    Act {
        role: "scout",
        hands_in: done("search.rs matters."),
        ..Act::default()
    }
}

fn builder(lines: &str) -> Act {
    let write = json!({"file_path": r"D:\Demo\search.rs", "content": lines});
    Act {
        role: "builder",
        tools: vec![("Write", write, true)],
        hands_in: done("Search added."),
        ..Act::default()
    }
}

fn reviewer(verdict: Value) -> Act {
    let hands_in = Some(("crafter_submit_review", verdict));
    Act {
        role: "reviewer",
        hands_in,
        ..Act::default()
    }
}

#[tokio::test(start_paused = true)]
async fn an_ordinary_request_from_scout_to_report() {
    let finding = json!({"verdict": "revise", "findings": [
        {"file": "search.rs", "line": 2, "problem": "Empty input crashes."}]});
    let acts = vec![
        scout(),
        builder("1\n2\n3\n4\n5"),
        reviewer(finding),
        builder("1\n2\n3\n4\n6"),
        reviewer(json!({"verdict": "accept"})),
    ];
    let setup = setup(2, Zone::Green, acts);
    setup
        .king
        .order("Search", "Add a search function and a test")
        .unwrap();
    assert_eq!(setup.end().await, RunState::Done);
    {
        let books = setup.books.lock().unwrap();
        let roles: Vec<_> = books
            .prompts
            .iter()
            .map(|(role, _)| role.as_str())
            .collect();
        assert_eq!(
            roles,
            ["scout", "builder", "reviewer", "builder", "reviewer"]
        );
        assert!(books.prompts[1].1.contains("search.rs matters."));
        assert!(books.prompts[2].1.contains("+5"));
        assert!(
            books.prompts[3]
                .1
                .contains("search.rs:2: Empty input crashes.")
        );
        assert_eq!((books.running, books.stopped), (0, 5));
    }
    let header = setup.card(MessageKind::Rungroup).unwrap();
    assert_eq!(
        (&header.fields["status"], &header.fields["done"]),
        (&json!("done"), &json!(2))
    );
    let report = setup.card(MessageKind::Report).unwrap();
    let path = report.fields["path"].as_str().unwrap();
    assert_eq!(path, "02-Projects/demo/Tasks/T-0001/Reports/final.md");
    let open = setup.king.act(&report.id, "open").unwrap().unwrap();
    assert_eq!(open.as_deref(), Some(path));
    assert!(setup.note("run-0001/run.md").starts_with("done"));
    assert!(
        setup
            .note("run-0001/timeline.md")
            .contains("[reviewer-1]  The work is accepted")
    );
    assert!(
        setup
            .note("T-0001.02/Review/review-01.md")
            .contains("Empty input")
    );
    assert!(
        setup
            .note("02-add-a-search-function-and-a.md")
            .contains("search.rs")
    );
    assert!(
        setup
            .note("T-0001.01/task.md")
            .contains("## Definition of done")
    );
    // The numbers go on.
    setup.books.lock().unwrap().acts = vec![builder("1")].into();
    setup.king.order("Typo", "Fix the typo in README").unwrap();
    setup
        .until("run 2", |s| s.board.run().unwrap().0.0 == "run-0002")
        .await;
    assert_eq!(setup.end().await, RunState::Done);
}

#[tokio::test(start_paused = true)]
async fn a_large_plan_waits_for_the_user_and_runs_side_by_side() {
    let step = |title: &str, on: &[usize]| {
        json!({"title": title, "role": "builder",
        "goal": "Do it", "depends_on": on})
    };
    let steps =
        json!({"steps": [step("a", &[]), step("b", &[]), step("c", &[]), step("d", &[1, 2, 3])]});
    let plan = Act {
        role: "king",
        hands_in: Some(("crafter_submit_plan", steps)),
        ..Act::default()
    };
    let mut acts = vec![plan];
    acts.extend((0..4).map(|_| builder("1")));
    let setup = setup(2, Zone::Green, acts);
    setup
        .king
        .order("Refactor", "Refactor the indexer")
        .unwrap();
    setup
        .until("a question", |s| {
            s.card(MessageKind::Plan)
                .is_some_and(|c| c.fields.get("status") == Some(&json!("pending")))
        })
        .await;
    assert_eq!(setup.books.lock().unwrap().prompts.len(), 1);
    let card = setup.card(MessageKind::Plan).unwrap().id;
    setup.king.act(&card, "start").unwrap().unwrap();
    assert!(setup.king.act(&card, "start").unwrap().is_err());
    assert_eq!(setup.end().await, RunState::Done);
    assert_eq!(setup.books.lock().unwrap().most, 2);
}

#[tokio::test(start_paused = true)]
async fn stop_ends_the_run_and_forgets_what_waits() {
    let hangs = Act {
        role: "scout",
        hangs: true,
        ..Act::default()
    };
    let setup = setup(2, Zone::Green, vec![hangs]);
    setup.king.order("One", "Add a search").unwrap();
    setup.king.order("Two", "Add a sort").unwrap();
    let scout = AgentId("scout-1".into());
    setup
        .until("work", |s| {
            s.board
                .agent(&scout)
                .is_some_and(|a| a.state == AgentState::Working)
        })
        .await;
    setup.king.stop();
    assert_eq!(setup.end().await, RunState::Cancelled);
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(setup.board.run().unwrap().1, "One");
    assert_eq!(
        setup.board.agent(&scout).unwrap().state,
        AgentState::Stopped
    );
    assert_eq!(setup.books.lock().unwrap().running, 0);
}

fn typo(setup: &Setup) {
    setup.king.order("Typo", "Fix the typo in README").unwrap();
}

fn reason(card: &ChatMessage) -> &str {
    card.fields["detail"].as_str().unwrap()
}

#[tokio::test(start_paused = true)]
async fn results_are_not_taken_on_trust() {
    // No result, twice.
    let silent = Act {
        role: "builder",
        ..Act::default()
    };
    let one = setup(1, Zone::Green, vec![silent.clone(), silent]);
    typo(&one);
    let card = one.press(MessageKind::Error, "stop").await;
    assert!(reason(&card).contains("without handing in"));
    assert_eq!(one.end().await, RunState::Failed);
    assert_eq!(one.books.lock().unwrap().prompts.len(), 2);

    // It says that a test passed, but never ran it.
    let mut liar = builder("1");
    let claim = json!({"status": "completed", "summary": "Done.",
        "checks": [{"name": "cargo test", "passed": true}]});
    liar.hands_in = Some(("crafter_submit_result", claim));
    let two = setup(1, Zone::Green, vec![liar.clone(), liar.clone(), liar]);
    typo(&two);
    two.press(MessageKind::Error, "stop").await;
    assert_eq!(two.end().await, RunState::Failed);
    assert!(
        two.books.lock().unwrap().prompts[1]
            .1
            .contains("was not run")
    );

    // Too long. The user lets it go on.
    let hangs = Act {
        role: "builder",
        hangs: true,
        ..Act::default()
    };
    let three = setup(1, Zone::Green, vec![hangs, builder("1")]);
    typo(&three);
    let card = three.press(MessageKind::Error, "retry").await;
    assert_eq!(card.fields["errorClass"], json!(ErrorClass::TaskTimeout));
    assert_eq!(three.end().await, RunState::Done);
}

#[tokio::test(start_paused = true)]
async fn only_harmless_failures_are_tried_again_unasked() {
    let away = Act {
        role: "builder",
        breaks: Some(ErrorClass::ProviderFailure),
        ..Act::default()
    };
    let one = setup(
        1,
        Zone::Green,
        vec![away.clone(), away.clone(), builder("1")],
    );
    typo(&one);
    assert_eq!(one.end().await, RunState::Done);
    assert!(one.card(MessageKind::Error).is_none());

    // Something was changed already, so the user decides.
    let mut half = away.clone();
    half.tools = builder("1").tools;
    let two = setup(1, Zone::Green, vec![half, builder("2")]);
    typo(&two);
    two.press(MessageKind::Error, "retry").await;
    assert_eq!(two.end().await, RunState::Done);

    // Signing in is for the user. A step can be left out.
    let mut out = away;
    (out.role, out.breaks) = ("scout", Some(ErrorClass::AuthenticationFailure));
    let three = setup(1, Zone::Green, vec![out, builder("1")]);
    three.king.order("Search", "Add a search function").unwrap();
    let card = three.press(MessageKind::Error, "skip").await;
    assert_eq!(card.fields["title"], "Claude Code is not signed in");
    assert_eq!(three.end().await, RunState::Done);
    assert!(
        three.books.lock().unwrap().prompts[1]
            .1
            .contains("was skipped")
    );
}

#[tokio::test(start_paused = true)]
async fn an_agent_that_goes_in_circles_is_stopped() {
    let again = ("Bash", json!({"command": "make"}), false);
    let circles = Act {
        role: "builder",
        tools: vec![again; 6],
        hangs: true,
        ..Act::default()
    };
    let setup = setup(1, Zone::Green, vec![circles]);
    typo(&setup);
    let card = setup.press(MessageKind::Error, "stop").await;
    assert_eq!(card.fields["errorClass"], json!(ErrorClass::LoopDetected));
    assert_eq!(setup.end().await, RunState::Failed);
    let books = setup.books.lock().unwrap();
    assert_eq!((books.refused.len(), books.running), (2, 0));
    assert!(books.refused[0].contains("Change your approach"));
}

#[tokio::test(start_paused = true)]
async fn a_paused_agent_waits_before_its_next_tool() {
    let setup = setup(1, Zone::Green, vec![builder("1")]);
    let (king, one) = (AgentId("king".into()), AgentId("builder-1".into()));
    assert!(setup.king.control(&king, Control::Pause).is_err());
    typo(&setup);
    setup
        .until("work", |s| {
            s.board
                .agent(&one)
                .is_some_and(|a| a.state == AgentState::Working)
        })
        .await;
    setup.king.control(&one, Control::Pause).unwrap();
    setup.king.control(&king, Control::Pause).unwrap();
    setup.king.control(&one, Control::Resume).unwrap();
    // Longer than a task may take.
    tokio::time::sleep(Duration::from_secs(100)).await;
    assert_eq!(setup.board.run().unwrap().2, RunState::Paused);
    assert_eq!(setup.books.lock().unwrap().stopped, 0);
    setup.king.control(&king, Control::Resume).unwrap();
    assert_eq!(setup.end().await, RunState::Done);
}

#[tokio::test(start_paused = true)]
async fn a_run_goes_on_after_crafter_was_closed() {
    let hangs = Act {
        hangs: true,
        hands_in: None,
        ..builder("1")
    };
    let first = setup(1, Zone::Green, vec![scout(), hangs]);
    first.king.order("Search", "Add a search function").unwrap();
    let file = first.dir.path().join("king.run.json");
    let written = || std::fs::read_to_string(&file).unwrap_or_default();
    first
        .until("a change", |_| written().contains("search.rs\"]"))
        .await;
    let kept = written();
    first.king.stop();
    first.end().await;
    first.until("the end of the file", |_| !file.exists()).await;

    // As if it had never been stopped.
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("king.run.json"), kept).unwrap();
    let second = setup_in(dir, 1, Zone::Green, vec![builder("1")]);
    second.king.recover();
    let card = second.press(MessageKind::Recovery, "resume").await;
    assert_eq!(card.fields["checkpoint"], 1);
    assert_eq!(card.fields["filesSince"], json!([r"D:\Demo\search.rs"]));
    assert!(second.king.act(&card.id, "abandon").unwrap().is_err());
    assert_eq!(second.end().await, RunState::Done);
    assert_eq!(second.board.run().unwrap().0.0, "run-0001");
    let books = second.books.lock().unwrap();
    // The Scout does not work again.
    assert_eq!(books.prompts.len(), 1);
    assert!(books.prompts[0].1.contains("search.rs matters."));
}

#[tokio::test(start_paused = true)]
async fn a_fix_that_was_seen_to_work_becomes_a_lesson() {
    let mut act = builder("1");
    let test = json!({"command": "cargo test"});
    act.tools.push(("Bash", test.clone(), false));
    act.tools.push(("Bash", test, true));
    let lesson = |verification: &str| {
        json!({"symptom": "It crashed", "cause": "Empty input", "fix": "Check for it",
            "verification": verification})
    };
    act.lessons = vec![lesson("cargo test"), lesson("I looked at it")];
    let setup = setup(1, Zone::Green, vec![act]);
    typo(&setup);
    assert_eq!(setup.end().await, RunState::Done);
    let books = setup.books.lock().unwrap();
    let verified: Vec<_> = books.lessons.iter().map(|lesson| lesson.verified).collect();
    assert_eq!(verified, [true, false]);
    assert_eq!(
        setup.card(MessageKind::Lesson).unwrap().fields["path"],
        "lesson.md"
    );
}

#[tokio::test(start_paused = true)]
async fn questions_and_yellow_folders() {
    let setup = setup(1, Zone::Yellow, Vec::new());
    setup
        .king
        .order("Q", "What did we decide about the index?")
        .unwrap();
    assert_eq!(setup.end().await, RunState::Done);
    assert!(
        setup.card(MessageKind::Text).unwrap().fields["text"]
            .as_str()
            .unwrap()
            .contains("Ask in the chat")
    );
    setup.king.order("Typo", "Fix the typo in README").unwrap();
    setup
        .until("a question", |s| {
            s.card(MessageKind::Plan)
                .is_some_and(|c| c.fields.contains_key("status"))
        })
        .await;
    let card = setup.card(MessageKind::Plan).unwrap().id;
    setup.king.act(&card, "cancel").unwrap().unwrap();
    assert_eq!(setup.end().await, RunState::Cancelled);
}

#[tokio::test(start_paused = true)]
async fn a_playbook_runs_from_its_start_to_its_report() {
    let text = "---\ntype: playbook\ntitle: Search\nversion: 2\nparams: [what]\n---\n## Steps\n\
        1. scout: Look for {what}.\n\
        2. builder: Add a search for {what}. Depends on: 1.\n\
        3. reviewer: Review it. Depends on: 2.\n\n## Rules\n- No trees.\n";
    let acts = vec![
        scout(),
        builder("1"),
        reviewer(json!({"verdict": "accept"})),
    ];
    let setup = setup(2, Zone::Green, acts);
    let playbook = Playbook::read(&Note::parse(text), &setup.king.workers()).unwrap();
    let values = BTreeMap::from([("what".to_owned(), "names".to_owned())]);
    setup.king.play(playbook.fill("s.md", &values)).unwrap();
    assert_eq!(setup.end().await, RunState::Done);
    setup
        .until("the outcome", |s| {
            !s.books.lock().unwrap().outcomes.is_empty()
        })
        .await;
    let books = setup.books.lock().unwrap();
    // One changed line would not get a review by itself.
    let roles: Vec<_> = books
        .prompts
        .iter()
        .map(|(role, _)| role.as_str())
        .collect();
    assert_eq!(roles, ["scout", "builder", "reviewer"]);
    let task = &books.prompts[1].1;
    assert!(task.contains("a search for names") && task.contains("No trees."));
    let outcome = &books.outcomes[0];
    assert_eq!(outcome.playbook.as_deref(), Some("s.md (version 2)"));
    assert_eq!(
        (outcome.status, outcome.tools.as_slice()),
        ("done", &["Write".to_owned()][..])
    );
}
