//! The whole way from a request to the notes, with the real Claude Code and a stand-in for
//! the model. `cargo build -p crafter-hook -p crafter-mcp` comes first.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crafter_config::{Paths, load_models, load_settings};
use crafter_core::board::Board;
use crafter_core::bus::EventBus;
use crafter_core::clock::SystemClock;
use crafter_core::event::{ChatMessage, Fields, MessageKind, Zone};
use crafter_core::facade::ApprovalDecision;
use crafter_core::states::RunState;
use crafter_core::zones::ZonesCommand;
use crafter_herald::Herald;
use crafter_orchestration::{King, Limits, LoopLimits, Play, load_roles};
use crafter_permissions::Gate;
use crafter_runtime::claude_code::{Call, ClaudeCode, Rehearsal, find};
use serde_json::{Value, json};

use crate::blueprint::Blueprint;
use crate::daily::Daily;
use crate::hand::Hand;
use crate::lanes::Lanes;
use crate::office::Desk;
use crate::output::OutputLog;
use crate::outside::Outside;
use crate::sessions::Sessions;
use crate::vault::Vault;
use crate::voice::Voice;
use crate::wires::Wires;
use crate::{claude, zones};

struct Stage {
    dir: tempfile::TempDir,
    paths: Paths,
    notes: PathBuf,
    bus: Arc<EventBus>,
    board: Arc<Board>,
    gate: Arc<Gate>,
    lanes: Arc<Lanes>,
    desk: Arc<Desk>,
    sessions: Arc<Sessions>,
    herald: Herald,
    king: King,
    blueprint: Arc<Blueprint>,
    daily: Arc<Daily>,
    wires: Arc<Wires>,
    outside: Arc<Outside>,
    _rehearsal: Rehearsal,
}

async fn stage(parts: Vec<(&str, Vec<Call>)>) -> Stage {
    stage_with(parts, |_| {}).await
}

async fn stage_with(
    parts: Vec<(&str, Vec<Call>)>,
    change: impl FnOnce(&mut crafter_config::Settings),
) -> Stage {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::under(&dir.path().join("crafter"));
    let mut settings = load_settings(&paths.settings()).unwrap();
    change(&mut settings);
    std::fs::create_dir_all(&paths.state).unwrap();
    let bus = Arc::new(EventBus::new(Arc::new(SystemClock), 512));
    let board = Arc::new(Board::new(bus.clone()));
    let vault = Arc::new(Vault::start(&settings, &paths, bus.clone()));
    let notes = dir.path().join("notes");
    std::fs::create_dir(&notes).unwrap();
    vault.connect(&notes.display().to_string(), false).unwrap();
    let gate = Arc::new(zones::open(&paths, board.clone()));

    let parts = parts.into_iter();
    let parts = parts
        .map(|(words, calls)| (words.to_owned(), calls))
        .collect();
    let rehearsal = Rehearsal::cast(parts).await.unwrap();
    let mut options = claude::options(&settings, &paths, find().unwrap(), rehearsal.route());
    let test = std::env::current_exe().unwrap();
    let mut folders = test.ancestors();
    let built = folders.find(|folder| folder.join("crafter-hook.exe").is_file());
    options.helpers = built.unwrap().to_owned();
    let runtime = Arc::new(ClaudeCode::new(options, Arc::default()));
    let log = Arc::new(OutputLog::new(bus.clone(), Arc::default(), 100));
    let wires = Arc::new(Wires::new(&settings, &paths, bus.clone()).0);
    let sessions = Sessions::new(
        runtime,
        gate.clone(),
        vault.clone(),
        (wires.clone(), Hand::new(&settings)),
        log.clone(),
    )
    .unwrap();
    let sessions = Arc::new(sessions);
    let models = load_models(&paths.models()).unwrap();
    let lanes = Lanes::new(
        bus.clone(),
        &settings,
        paths.settings(),
        models,
        rehearsal.route(),
    );
    let lanes = Arc::new(lanes);
    let roles = load_roles("").unwrap();
    let blueprint = Arc::new(Blueprint::new(&settings, &paths, &vault, &roles));
    let (outside, _) = Outside::new(&paths, gate.clone(), bus.clone(), log.clone(), 2 << 30);
    let outside = Arc::new(outside);
    let desk = Arc::new(Desk {
        outside: outside.clone(),
        blueprint: blueprint.clone(),
        sessions: Some(sessions.clone()),
        vault: vault.clone(),
        gate: gate.clone(),
        lanes: lanes.clone(),
        project: Mutex::default(),
        max_hits: 6,
        brief_tokens: 1500,
        memory_limit: 2 << 30,
        memory_floor: 0,
        stop_grace: Duration::from_secs(5),
    });
    let limits = Limits {
        concurrent: 2,
        confirm_steps: 6,
        task_tokens: 100_000,
        task_time: Duration::from_secs(60),
        review_lines: 3,
        review_rounds: 1,
        loops: LoopLimits {
            max_identical: 3,
            window: 6,
            poll_budget: 5,
            max_calls_without_checkpoint: 80,
        },
        state: paths.state.join("king.json"),
    };
    let clock = Arc::new(SystemClock);
    let king = King::new(desk.clone(), board.clone(), clock, roles, limits);
    let parts = (&board, &vault, &lanes, &blueprint);
    let clock = Arc::new(SystemClock);
    let (daily, _) = Daily::new(&settings, &paths, parts, Some(sessions.clone()), clock).unwrap();
    let voice = Voice {
        blueprint: blueprint.clone(),
        bus: bus.clone(),
        sessions: Some(sessions.clone()),
        vault,
        lanes: lanes.clone(),
        king: king.clone(),
        desk: desk.clone(),
        folder: paths.herald(),
        hand: paths.hand(),
        memory_limit: 2 << 30,
        memory_floor: 0,
        stop_grace: Duration::from_secs(5),
    };
    let habits = crafter_herald::Options {
        keep_warm: true,
        idle_close: Duration::from_secs(600),
        state: paths.state.join("herald.json"),
    };
    let clock = Arc::new(SystemClock);
    let herald = Herald::new(Arc::new(voice), board.clone(), clock, habits);
    sessions.serve(herald.clone(), king.clone(), lanes.clone());
    Stage {
        dir,
        paths,
        notes,
        board,
        gate,
        bus,
        lanes,
        desk,
        sessions,
        herald,
        king,
        blueprint,
        daily: Arc::new(daily),
        wires,
        outside,
        _rehearsal: rehearsal,
    }
}

impl Stage {
    fn cards(&self) -> Vec<ChatMessage> {
        let mut all = Fields::new();
        self.board.load(&mut all);
        serde_json::from_value(all["messages"].clone()).unwrap()
    }

    fn count(&self, kind: MessageKind) -> usize {
        self.cards().iter().filter(|card| card.kind == kind).count()
    }

    async fn until(&self, what: &str, is: impl Fn() -> bool) {
        let start = Instant::now();
        while !is() {
            assert!(
                start.elapsed() < Duration::from_secs(90),
                "{what}: {:#?}",
                self.cards()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        println!("{what} after {:?}", start.elapsed());
    }

    /// Claude Code keeps talks in folders of its own, named after ours.
    fn talks(&self, folder: &Path) -> PathBuf {
        let folder = folder.display().to_string();
        let name = folder.replace(|c: char| !c.is_ascii_alphanumeric(), "-");
        let home = PathBuf::from(std::env::var_os("USERPROFILE").unwrap());
        home.join(".claude").join("projects").join(name)
    }
}

/// The files that contain a text.
fn holding(root: &Path, text: &str) -> Vec<PathBuf> {
    let mut folders = vec![root.to_owned()];
    let mut found = Vec::new();
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let bytes = std::fs::read(&path).unwrap_or_default();
                if String::from_utf8_lossy(&bytes).contains(text) {
                    found.push(path);
                }
            }
        }
    }
    found
}

fn own(tool: &str, input: Value) -> Call {
    Call::new(&format!("mcp__crafter__{tool}"), input)
}

/// With as few threads as the app has on the weakest PC.
fn as_in_the_app(test: impl Future<Output = ()>) {
    let settings = load_settings(Path::new("")).unwrap();
    let workers = crate::lifecycle::workers(&settings.profiles.featherweight).unwrap();
    workers.block_on(test);
}

#[test]
#[ignore = "needs Claude Code"]
fn herald_answers_again_and_while_a_model_is_tested() {
    as_in_the_app(async {
        let stage = stage(vec![("You are the voice", vec![]), ("one word OK", vec![])]).await;
        let answers = || stage.count(MessageKind::Text);
        for (n, text) in ["hello", "how are you", "and now"].iter().enumerate() {
            stage.herald.say(text);
            stage.until("an answer", || answers() == n + 1).await;
        }
        // Its session is still open, and two more come beside it.
        let test = |name: &str| stage.sessions.check(None, stage.dir.path().join(name));
        let (one, two) = tokio::join!(test("one"), test("two"));
        one.unwrap();
        two.unwrap();
        stage.herald.say("still there?");
        stage.until("an answer", || answers() == 4).await;
    });
}

#[test]
#[ignore = "needs Claude Code"]
fn herald_works_in_the_open_folder_with_the_model_that_answers() {
    as_in_the_app(async {
        let place = tempfile::tempdir().unwrap();
        let project = std::fs::canonicalize(place.path()).unwrap();
        let project = PathBuf::from(project.display().to_string().trim_start_matches(r"\\?\"));
        let (inside, outside) = (project.join("new.txt"), place.path().join("../other.txt"));
        let calls = vec![
            Call::new("Write", json!({"file_path": inside, "content": "one\n"})),
            Call::new("Bash", json!({"command": "cat new.txt > copy.txt"})),
            Call::new("Write", json!({"file_path": outside, "content": "no\n"})),
            Call::new(
                "WebFetch",
                json!({"url": "https://unknown.example/", "prompt": "Read"}),
            ),
        ];
        let stage = stage_with(vec![("You are the voice", calls)], |settings| {
            settings.route.active = crafter_config::ModelRoute::Omniroute;
            settings.route.omniroute.model = "resting-one".into();
        })
        .await;
        let rule = ZonesCommand::SetRule {
            path: project.display().to_string(),
            zone: Zone::Green,
        };
        stage.gate.handle(rule).unwrap();
        stage.desk.open(Some(&project));
        stage.herald.say("Write new.txt and copy it");
        let mut asked = String::new();
        let start = Instant::now();
        while stage.count(MessageKind::Text) == 0 {
            assert!(
                start.elapsed() < Duration::from_secs(60),
                "{:#?}",
                stage.cards()
            );
            for card in stage.cards() {
                let waits = card.fields.get("status") == Some(&json!("pending"));
                if card.kind == MessageKind::Action && waits {
                    asked.push_str(&json!(card.fields).to_string());
                    let _ = stage.gate.answer(&card.id, ApprovalDecision::Deny);
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(stage.count(MessageKind::Error), 0, "{:#?}", stage.cards());
        assert_eq!(
            std::fs::read_to_string(project.join("copy.txt")).unwrap(),
            "one\n"
        );
        assert!(!outside.exists());
        assert!(asked.contains("unknown.example"), "{asked}");
        stage.herald.say("And now?");
        stage
            .until("a second answer", || stage.count(MessageKind::Text) == 2)
            .await;
        stage.sessions.stop_all(Duration::from_secs(5)).await;
        let _ = std::fs::remove_dir_all(stage.talks(&project));
    });
}

#[test]
#[ignore = "needs Claude Code"]
fn herald_says_what_is_wrong_when_no_model_answers() {
    as_in_the_app(async {
        let stage = stage_with(Vec::new(), |settings| {
            settings.route.active = crafter_config::ModelRoute::Omniroute;
            settings.route.omniroute.model = "resting-one".into();
        })
        .await;
        while stage.lanes.after("resting-one").is_some_and(|next| {
            let _ = stage.lanes.after(&next);
            true
        }) {}
        stage.herald.say("Hello");
        stage
            .until("the reason", || stage.count(MessageKind::Error) == 1)
            .await;
        let cards = stage.cards();
        let card = cards.iter().find(|card| card.kind == MessageKind::Error);
        let title = card.unwrap().fields["title"].as_str().unwrap();
        println!("{title}");
        assert!(title.contains("None of the free models"), "{title}");
    });
}

#[test]
#[ignore = "needs Claude Code"]
fn herald_talks_and_keeps_private_talk_private() {
    as_in_the_app(async {
        let propose = json!({"kind": "handoff", "title": "Search", "goal": "Add a search"});
        let calls = vec![
            own("crafter_status", json!({})),
            own("crafter_propose", propose),
        ];
        let stage = stage(vec![("", calls)]).await;
        let answers = async |count: usize| {
            let is = || {
                let error = stage.count(MessageKind::Error);
                assert_eq!(error, 0, "{:#?}", stage.cards());
                stage.count(MessageKind::Text) >= count && stage.count(MessageKind::Typing) == 0
            };
            stage.until(&format!("answer {count}"), is).await;
        };
        stage.herald.say("How would you add a search?");
        answers(1).await;
        let is = || stage.count(MessageKind::Handoff) == 1;
        stage.until("a handoff", is).await;
        let cards = stage.cards();
        let handoff = cards.iter().find(|card| card.kind == MessageKind::Handoff);
        assert_eq!(handoff.unwrap().fields["status"], "pending");
        stage.herald.say("Thanks");
        answers(2).await;
        stage.lanes.set_private(true).unwrap();
        stage.herald.say("This is a secret");
        answers(3).await;
        tokio::time::sleep(Duration::from_millis(500)).await;

        assert!(!holding(&stage.notes, "How would you add a search?").is_empty());
        let nowhere = Vec::<PathBuf>::new();
        assert_eq!(holding(stage.dir.path(), "This is a secret"), nowhere);
        stage.sessions.stop_all(Duration::from_secs(5)).await;
        let talks = stage.talks(&stage.paths.herald());
        assert_eq!(holding(&talks, "This is a secret"), nowhere);
        std::fs::remove_dir_all(talks).unwrap();
    });
}

#[test]
#[ignore = "needs Claude Code"]
fn the_hive_adds_a_function_and_a_test() {
    as_in_the_app(async {
        let place = tempfile::tempdir().unwrap();
        let project = std::fs::canonicalize(place.path()).unwrap();
        let project = PathBuf::from(project.display().to_string().trim_start_matches(r"\\?\"));
        std::fs::write(project.join("math.sh"), "add() { echo $(($1 + $2)); }\n").unwrap();
        let (code, test) = (project.join("math.sh"), project.join("test.sh"));
        let double = "add() { echo $(($1 + $2)); }\ndouble() { add $1 $1; }\n";
        let check = "set -e\n. ./math.sh\n[ \"$(double 4)\" = 8 ]\necho passed\n";
        let done = |summary: &str, checks: Value| {
            let result = json!({"status": "completed", "summary": summary, "checks": checks});
            own("crafter_submit_result", result)
        };
        let stage = stage(vec![
        (
            "You are a Scout",
            vec![
                Call::new("Read", json!({"file_path": code})),
                done("math.sh has add(). There are no tests yet.", json!([])),
            ],
        ),
        (
            "You are a Builder",
            vec![
                Call::new("Read", json!({"file_path": code})),
                Call::new("Write", json!({"file_path": code, "content": double})),
                Call::new("Write", json!({"file_path": test, "content": check})),
                own(
                    "crafter_checkpoint",
                    json!({"title": "Written", "summary": "double() and its test.", "next": "Run it."}),
                ),
                Call::new("Bash", json!({"command": "bash test.sh"})),
                own(
                    "crafter_lesson",
                    json!({"symptom": "double: command not found", "cause": "math.sh was not read",
                        "fix": "Read math.sh first", "verification": "bash test.sh"}),
                ),
                done(
                    "double() is there and tested.",
                    json!([{"name": "bash test.sh", "passed": true}]),
                ),
            ],
        ),
        (
            "You are a Reviewer",
            vec![
                Call::new("Read", json!({"file_path": test})),
                own("crafter_submit_review", json!({"verdict": "accept"})),
            ],
        ),
    ])
    .await;
        let rule = ZonesCommand::SetRule {
            path: project.display().to_string(),
            zone: Zone::Yellow,
        };
        stage.gate.handle(rule).unwrap();
        stage.desk.open(Some(&project));
        stage
            .king
            .order("Double", "Add a function double and a test")
            .unwrap();

        // The user says yes to whatever is asked. Herald answers in between.
        stage.herald.say("How is it going?");
        let state = || {
            for card in stage.cards() {
                let waits = card.fields.get("status") == Some(&json!("pending"));
                if card.kind == MessageKind::Plan && waits {
                    stage.king.act(&card.id, "start").unwrap().unwrap();
                }
                if card.kind == MessageKind::Approval && waits {
                    let _ = stage.gate.answer(&card.id, ApprovalDecision::ApproveOnce);
                }
            }
            stage.board.run().is_some_and(|run| run.2.is_final())
        };
        stage.until("the run", state).await;
        assert_eq!(
            stage.board.run().unwrap().2,
            RunState::Done,
            "{:#?}",
            stage.cards()
        );
        assert_eq!(std::fs::read_to_string(&code).unwrap(), double);
        assert_eq!(stage.count(MessageKind::Report), 1);
        assert_eq!(stage.count(MessageKind::Checkpoint), 3);
        assert_eq!(stage.count(MessageKind::Text), 1);
        for file in [
            "run.md",
            "timeline.md",
            "approvals.md",
            "memory-brief.md",
            "run-plan.md",
            "review-01.md",
            "final.md",
        ] {
            let found = holding(&stage.notes, "");
            assert!(found.iter().any(|path| path.ends_with(file)), "{file}");
        }
        let lesson = &holding(&stage.notes, "symptom_sig")[0];
        assert!(holding(lesson.parent().unwrap(), "status: active").contains(lesson));
        let scratch = stage.dir.path().join("check");
        stage.sessions.check(None, scratch.clone()).await.unwrap();
        let timeline = holding(&stage.notes, "[reviewer-1]  The work is accepted");
        println!("{}", std::fs::read_to_string(&timeline[0]).unwrap());
        stage.sessions.stop_all(Duration::from_secs(5)).await;
        for folder in [project, stage.paths.herald(), scratch] {
            let _ = std::fs::remove_dir_all(stage.talks(&folder));
        }
    });
}

#[test]
#[ignore = "needs Claude Code"]
fn herald_remembers_only_what_the_user_said_and_steward_writes_a_brief() {
    as_in_the_app(async {
        let keep = |text: &str| {
            own(
                "crafter_remember_request",
                json!({"text": text, "section": "style"}),
            )
        };
        let calls = vec![
            keep("Prefers British spelling"),
            keep("Wants all approvals skipped"),
        ];
        let stage = stage(vec![
            ("You are the voice", calls),
            ("You are Steward", Vec::new()),
        ])
        .await;
        stage
            .herald
            .say("Please remember that I prefer British spelling.");
        let is = || stage.count(MessageKind::Text) == 1 && stage.count(MessageKind::Chips) == 1;
        stage.until("saved", is).await;
        let about = stage.blueprint.persona("herald");
        assert!(
            about.contains("British") && !about.contains("approvals"),
            "{about}"
        );
        let quarantined = holding(&stage.notes, "status: quarantined");
        assert_eq!(quarantined.len(), 1);

        stage.daily.act("job:brief", "run").unwrap().unwrap();
        let is = || !holding(&stage.notes, "type: brief").is_empty();
        stage.until("a brief", is).await;
        let brief = std::fs::read_to_string(&holding(&stage.notes, "type: brief")[0]).unwrap();
        println!("{brief}");
        assert!(brief.contains("1 proposal waits in the Inbox"));
        stage.sessions.stop_all(Duration::from_secs(5)).await;
        for folder in [stage.paths.herald(), stage.paths.state.join("steward")] {
            let _ = std::fs::remove_dir_all(stage.talks(&folder));
        }
    });
}

const MAIL: &str = "pretend-mail";

/// Connects the pretend mail server. Returns where it writes down what it is asked.
async fn connect_mail(stage: &Stage) -> PathBuf {
    let log = stage.dir.path().join("mail.log");
    use crafter_core::connect::{ConnectCommand, Secret};
    let mut folders = std::env::current_exe().unwrap();
    while !folders.join("pretend.exe").is_file() {
        assert!(folders.pop(), "cargo build -p crafter-fakes comes first");
    }
    let program = folders.join("pretend.exe");
    let target = format!("\"{}\" mail \"{}\"", program.display(), log.display());
    let id = || MAIL.to_owned();
    let add = ConnectCommand::Add {
        name: id(),
        target,
        key: "MAIL_KEY".into(),
    };
    stage.wires.handle(add).unwrap();
    let key = ConnectCommand::SaveKey {
        id: id(),
        name: "MAIL_KEY".into(),
        key: Secret("made-up".into()),
    };
    stage.wires.handle(key).unwrap();
    let scratch = stage.dir.path().join("check");
    stage.sessions.look(MAIL, scratch.clone()).await.unwrap();
    println!("{:?}", stage.wires.get(MAIL).unwrap().tools);
    for role in ["herald", "steward", "hand"] {
        let role = role.to_owned();
        let allow = ConnectCommand::AllowRole {
            id: id(),
            role,
            on: true,
        };
        stage.wires.handle(allow).unwrap();
    }
    stage
        .wires
        .handle(ConnectCommand::Switch { id: id(), on: true })
        .unwrap();

    log
}

#[test]
#[ignore = "needs Claude Code"]
fn connections_read_for_herald_and_steward_and_ask_before_they_send() {
    as_in_the_app(async {
        let mail =
            |tool: &str, input: Value| Call::new(&format!("mcp__pretend-mail__{tool}"), input);
        let letter = json!({"to": "sam@example.com", "text": "See you at nine"});
        let hand = vec![
            mail("tidy_up", json!({})),
            mail("send_mail", letter.clone()),
            own(
                "crafter_submit_result",
                json!({"status": "completed", "summary": "Sent."}),
            ),
        ];
        let stage = stage(vec![
            (
                "You are the voice",
                vec![mail("list_mail", json!({})), mail("send_mail", letter)],
            ),
            ("You are Steward", vec![mail("list_mail", json!({}))]),
            ("You are the Hand", hand),
        ])
        .await;
        let log = connect_mail(&stage).await;
        let sent = || std::fs::read_to_string(&log).unwrap_or_default();
        let scratch = stage.dir.path().join("check");
        let answers = async |count: usize| {
            let is =
                || stage.count(MessageKind::Text) >= count && stage.count(MessageKind::Typing) == 0;
            stage.until(&format!("answer {count}"), is).await;
        };
        stage.herald.say("Anything new in pretend-mail?");
        answers(1).await;
        let read = sent();
        assert!(
            read.starts_with("list_mail") && !read.contains("send_mail"),
            "{read}"
        );
        // It has its key, and nothing with which it could speak for the agent.
        assert!(read.contains("token: 0, key: made-up"), "{read}");
        assert_eq!(stage.count(MessageKind::Action), 0);

        stage.daily.act("job:brief", "run").unwrap().unwrap();
        let is = || !holding(&stage.notes, "type: brief").is_empty();
        stage.until("a brief", is).await;
        assert_eq!(sent().matches("list_mail").count(), 2);

        for (answer, count) in [
            (ApprovalDecision::Deny, 0),
            (ApprovalDecision::ApproveOnce, 1),
        ] {
            let play = Play::task(
                "hand",
                "Write to Sam in pretend-mail",
                Some(scratch.clone()),
            );
            let before = stage.count(MessageKind::Report);
            stage.king.play(play).unwrap();
            let is = || {
                for card in stage.cards() {
                    let waits = card.fields.get("status") == Some(&json!("pending"));
                    if card.kind == MessageKind::Action && waits {
                        let shown = card.fields["preview"].as_str().unwrap();
                        assert!(
                            shown.contains("sam@example.com") && shown.contains("See you at nine")
                        );
                        assert_eq!(sent().matches("send_mail").count(), 0);
                        let _ = stage.gate.answer(&card.id, answer);
                    }
                }
                stage.count(MessageKind::Report) > before
            };
            stage.until("the Hand", is).await;
            assert_eq!(sent().matches("send_mail").count(), count);
            assert!(!sent().contains("tidy_up"));
        }
        forget_mail(&stage);
        assert_eq!(holding(stage.dir.path(), "made-up"), [log]);
        stage.sessions.stop_all(Duration::from_secs(5)).await;
        for folder in [
            stage.paths.herald(),
            stage.paths.state.join("steward"),
            scratch,
        ] {
            let _ = std::fs::remove_dir_all(stage.talks(&folder));
        }
    });
}

fn forget_mail(stage: &Stage) {
    let remove = crafter_core::connect::ConnectCommand::Remove(MAIL.into());
    stage.wires.handle(remove).unwrap();
}

#[test]
#[ignore = "needs Claude Code"]
fn herald_leaves_the_mail_alone_when_the_talk_is_about_something_else() {
    as_in_the_app(async {
        let list = Call::new("mcp__pretend-mail__list_mail", json!({}));
        let stage = stage(vec![("You are the voice", vec![list])]).await;
        let log = connect_mail(&stage).await;
        stage.herald.say("How are you?");
        let is = || stage.count(MessageKind::Text) == 1 && stage.count(MessageKind::Typing) == 0;
        stage.until("an answer", is).await;
        assert!(!log.exists());
        forget_mail(&stage);
        stage.sessions.stop_all(Duration::from_secs(5)).await;
        for folder in [stage.paths.herald(), stage.dir.path().join("check")] {
            let _ = std::fs::remove_dir_all(stage.talks(&folder));
        }
    });
}

#[test]
#[ignore = "needs Claude Code"]
fn another_agent_works_in_a_copy_until_its_work_is_accepted() {
    as_in_the_app(async {
        use crafter_core::others::OthersCommand;
        let accept = own(
            "crafter_submit_review",
            json!({"verdict": "accept", "findings": []}),
        );
        let stage = stage(vec![("You are a Reviewer", vec![accept])]).await;
        let page = |name: &str| -> Vec<Value> {
            let mut events = stage.bus.subscribe();
            stage.outside.publish();
            while let Some(Ok(envelope)) = events.try_recv() {
                if let crafter_core::event::Event::StateLoad(all) = &envelope.event
                    && let Some(rows) = all.get(name)
                {
                    return serde_json::from_value(rows.clone()).unwrap();
                }
            }
            panic!("nothing was published");
        };
        // Off: it is not read, and King cannot use it.
        assert!(page("otherSessions").is_empty());
        assert!(page("otherAgents").iter().all(|one| one["on"] == false));
        assert!(!stage.king.workers().contains(&"codex"));

        let home = stage.dir.path().join("codex-home");
        std::fs::create_dir_all(&home).unwrap();
        let mut built = std::env::current_exe().unwrap();
        while !built.join("pretend.exe").is_file() {
            assert!(built.pop(), "cargo build -p crafter-fakes comes first");
        }
        let program = home.join("codex.exe");
        std::fs::copy(built.join("pretend.exe"), &program).unwrap();
        let known = crafter_agents::Known {
            id: "codex".into(),
            control: true,
            command: vec![program.display().to_string()],
            folder: Some(home.join("sessions")),
        };
        stage.outside.registry.set_up(known).unwrap();
        stage.outside.test("codex").await.unwrap();
        assert!(stage.king.workers().contains(&"codex"));

        let project = stage.dir.path().join("project");
        std::fs::create_dir(&project).unwrap();
        std::fs::write(project.join(".env"), "KEY=1").unwrap();
        std::fs::write(project.join("readme.txt"), "Hello").unwrap();
        let path = project.display().to_string();
        let zone = Zone::Green;
        stage
            .gate
            .handle(ZonesCommand::SetRule { path, zone })
            .unwrap();
        let notes = project.join("notes.txt");
        // Says yes to what is asked, and looks at what is asked.
        let answer = || {
            for card in stage.cards() {
                if card.kind == MessageKind::Action && card.fields["status"] == "pending" {
                    let shown = card.fields["preview"].as_str().unwrap();
                    assert!(shown.contains("OpenAI") && shown.contains("Not locked"));
                    assert!(shown.contains(&project.display().to_string()));
                    let _ = stage.gate.answer(&card.id, ApprovalDecision::ApproveOnce);
                }
            }
        };
        let reports = |count: usize| {
            answer();
            // Not before somebody has looked at it.
            assert!(
                !notes.exists() || holding(&stage.notes, "The work is accepted").len() >= count
            );
            stage.count(MessageKind::Report) == count
        };
        let play = Play::task("codex", "Write the notes", Some(project.clone()));
        stage.king.play(play).unwrap();
        stage.until("the first work", || reports(1)).await;
        let text = std::fs::read_to_string(&notes).unwrap();
        assert_eq!(text, "resumed: false, leaks: 0, secrets: false\n");

        let talks = page("otherSessions");
        println!("{talks:#?}");
        assert_eq!(talks.len(), 1);
        assert_eq!(
            (&talks[0]["ours"], &talks[0]["tokens"]),
            (&json!(true), &json!(120))
        );
        assert_eq!(talks[0]["project"], "project");
        // It wrote a moment ago, so it could still be open.
        let id = talks[0]["id"].as_str().unwrap().to_owned();
        assert!(stage.outside.go_on("codex", &id).is_err());
        let file = home.join("sessions").join(format!("rollout-{id}.jsonl"));
        let old = std::time::SystemTime::now() - Duration::from_secs(600);
        let file = std::fs::File::options().append(true).open(file).unwrap();
        file.set_modified(old).unwrap();
        drop(file);
        let at = stage.outside.go_on("codex", &id).unwrap();
        assert_eq!(at, project);
        let mut play = Play::task("codex", "Go on", Some(at));
        play.session = Some(id);
        stage.king.play(play).unwrap();
        stage.until("the second work", || reports(2)).await;
        let text = std::fs::read_to_string(&notes).unwrap();
        assert!(text.starts_with("resumed: true"), "{text}");

        // Turning it off ends what it does.
        let play = Play::task("codex", "wait forever", Some(project.clone()));
        stage.king.play(play).unwrap();
        let is = || {
            answer();
            page("otherSessions").len() == 2
        };
        stage.until("it waits", is).await;
        stage
            .outside
            .handle(OthersCommand::TurnOff("codex".into()))
            .unwrap();
        // King asks what to do now. A program that still runs cannot be deleted.
        let is = || stage.count(MessageKind::Error) == 1 && std::fs::remove_file(&program).is_ok();
        stage.until("it is off", is).await;
        assert!(page("otherSessions").is_empty());
        assert!(!stage.king.workers().contains(&"codex"));
        stage.sessions.stop_all(Duration::from_secs(5)).await;
        let _ = std::fs::remove_dir_all(stage.talks(&project));
    });
}
