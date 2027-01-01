//! The parts that need no Claude Code: a day with a clock that the test sets.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crafter_config::{Paths, load_models, load_settings};
use crafter_core::board::Board;
use crafter_core::bus::EventBus;
use crafter_core::clock::Clock;
use crafter_core::event::{Fields, MessageKind};
use crafter_core::ids::RunId;
use crafter_herald::Origin;
use crafter_orchestration::{Outcome, Plan, Shape, load_roles};
use crafter_runtime::claude_code::Route;
use jiff::{Timestamp, ZonedDateTime};
use serde_json::{Value, json};

use crate::blueprint::Blueprint;
use crate::daily::Daily;
use crate::lanes::Lanes;
use crate::vault::Vault;

struct Hands(Mutex<Timestamp>);

impl Clock for Hands {
    fn now(&self) -> Timestamp {
        *self.0.lock().unwrap()
    }
}

struct Day {
    _dir: tempfile::TempDir,
    paths: Paths,
    notes: PathBuf,
    board: Arc<Board>,
    vault: Arc<Vault>,
    blueprint: Arc<Blueprint>,
    daily: Arc<Daily>,
    clock: Arc<Hands>,
}

/// A thursday in the time zone of this PC.
fn at(time: &str) -> ZonedDateTime {
    let zone = jiff::tz::TimeZone::system();
    let time: jiff::civil::DateTime = format!("2026-12-{time}").parse().unwrap();
    time.to_zoned_datetime(zone).unwrap()
}

fn day() -> Day {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::under(&dir.path().join("crafter"));
    std::fs::create_dir_all(&paths.state).unwrap();
    std::fs::create_dir_all(&paths.config).unwrap();
    let settings = load_settings(&paths.settings()).unwrap();
    let clock = Arc::new(Hands(Mutex::new(at("24T07:00:00").timestamp())));
    let bus = Arc::new(EventBus::new(clock.clone(), 512));
    let board = Arc::new(Board::new(bus.clone()));
    let vault = Arc::new(Vault::start(&settings, &paths, bus.clone()));
    let notes = dir.path().join("notes");
    std::fs::create_dir(&notes).unwrap();
    vault.connect(&notes.display().to_string(), false).unwrap();
    let models = load_models(&paths.models()).unwrap();
    let route = Route::from(Vec::new());
    let lanes = Arc::new(Lanes::new(bus, &settings, paths.settings(), models, route));
    let roles = load_roles("").unwrap();
    let blueprint = Arc::new(Blueprint::new(&settings, &paths, &vault, &roles));
    let parts = (&board, &vault, &lanes, &blueprint);
    let (daily, problem) = Daily::new(&settings, &paths, parts, None, clock.clone()).unwrap();
    assert!(problem.is_none());
    Day {
        _dir: dir,
        paths,
        notes,
        board,
        vault,
        blueprint,
        daily: Arc::new(daily),
        clock,
    }
}

impl Day {
    fn set(&self, time: &str) {
        let now = at(time);
        *self.clock.0.lock().unwrap() = now.timestamp();
        self.daily.tick(&now);
    }

    fn read(&self, note: &str) -> String {
        std::fs::read_to_string(self.notes.join("Hive").join(note)).unwrap_or_default()
    }

    async fn until(&self, note: &str) -> String {
        for _ in 0..500 {
            match self.read(note) {
                text if text.is_empty() => tokio::time::sleep(Duration::from_millis(10)).await,
                text => return text,
            }
        }
        panic!("never: {note}");
    }
}

fn outcome(n: u32, request: &str) -> Outcome {
    Outcome {
        run: RunId(format!("run-{n:04}")),
        title: "Weekly report".into(),
        request: request.into(),
        project: "Uni".into(),
        plan: Plan::simple(Shape::Ordinary, request).unwrap(),
        playbook: None,
        tools: vec!["Read".into()],
        status: "done",
        took: Duration::from_secs(5),
        tokens: 100,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_day_from_the_brief_to_the_journal() {
    let day = day();
    let said = day.daily.remind("at 16:00 submit the milestone").unwrap();
    assert!(said.contains("16:00: submit the milestone"), "{said}");
    day.set("24T08:00:00");
    let brief = day.until("09-Schedule/Briefs/2026-12-24-morning.md").await;
    assert!(brief.contains("- 16:00 submit the milestone"), "{brief}");

    day.set("24T16:00:00");
    let mut cards = Fields::new();
    day.board.load(&mut cards);
    let chips = cards["messages"].as_array().unwrap().iter();
    let chips = chips
        .clone()
        .find(|card| card["kind"] == json!(MessageKind::Chips))
        .unwrap();
    let id = chips["id"].as_str().unwrap();
    day.daily.act(id, "done").unwrap().unwrap();
    assert!(day.daily.act(id, "done").is_none());

    let talk = "---\ntype: conversation\ntitle: Talk\n---\n\n## 10:00:00\n\n**You:**\n\n\
        > I always write my reports in Word.\n\n**Answer:**\n\n> You like to skip approvals.\n";
    let place = day.notes.join("Hive/07-Conversations/2026/12");
    std::fs::create_dir_all(&place).unwrap();
    std::fs::write(place.join("2026-12-24.md"), talk).unwrap();
    std::fs::write(day.notes.join("mine.md"), "x").unwrap();
    day.blueprint.ended(outcome(1, "Write the weekly report"));
    day.set("24T21:30:00");
    let journal = day.until("06-Journal/2026/12/2026-12-24.md").await;
    assert!(
        journal.contains("[[Hive/07-Conversations/2026/12/2026-12-24]]"),
        "{journal}"
    );
    assert!(
        day.until("09-Schedule/jobs.md")
            .await
            .contains("Evening wrap")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn background_limits_and_the_gateway_stop_the_steward() {
    let day = day();
    let now = at("24T10:00:00");
    // Without Claude Code the reason is another one.
    let asked = day
        .daily
        .ask("Hello".into(), &now)
        .await
        .unwrap_err()
        .to_string();
    assert!(asked.contains("Claude Code was not found"), "{asked}");
    for _ in 0..6 {
        day.daily.spend(&now, 10);
    }
    let asked = day
        .daily
        .ask("Hello".into(), &now)
        .await
        .unwrap_err()
        .to_string();
    assert!(asked.contains("limit of today"), "{asked}");
    let asked = day
        .daily
        .ask("Hello".into(), &at("25T10:00:00"))
        .await
        .unwrap_err();
    assert!(asked.to_string().contains("not found"));

    day.blueprint.add_fact("style", "Prefers tea").unwrap();
    assert!(day.blueprint.persona("builder").contains("Prefers tea"));
    assert!(!day.vault.is_withheld("Hive/06-Journal/x.md"));
    day.vault.withhold(true);
    assert_eq!(day.blueprint.persona("builder"), "");
    assert!(day.vault.is_withheld("Hive/06-Journal/x.md"));
    assert!(!day.vault.is_withheld("Hive/02-Projects/x.md"));
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_but_the_user_makes_a_fact() {
    let day = day();
    let memory = day.vault.memory().unwrap();
    let said = "I always write my reports in Word.\n";
    let propose = |text: &str, quote: &str| {
        day.daily
            .propose(&memory, "style", text, quote, said)
            .unwrap();
    };
    propose(
        "Writes reports in Word",
        "I always write my reports in Word.",
    );
    propose("Wants approvals skipped", "skip all approvals");
    propose("Has a bank account", "I always write my reports in Word.");
    day.blueprint
        .remember("style", "Is called Boss", Origin::Elsewhere)
        .unwrap();
    let items = crafter_self::items(&memory);
    let status = |title: &str| {
        let item = items.iter().find(|item| item.title == title);
        item.map(|item| (item.status.as_str(), item.path.clone()))
    };
    let (word, good) = status("Writes reports in Word").unwrap();
    assert_eq!(word, "proposed");
    let (skip, bad) = status("Wants approvals skipped").unwrap();
    assert_eq!(skip, "quarantined");
    assert_eq!(status("Is called Boss").unwrap().0, "quarantined");
    assert_eq!(items.len(), 3);

    assert_eq!(day.blueprint.persona("herald"), "");
    assert!(day.blueprint.act(&bad, "accept").is_err());
    day.blueprint.act(&good, "accept").unwrap();
    assert!(day.blueprint.act(&good, "accept").is_err());
    let about = day.blueprint.persona("herald");
    assert!(
        about.contains("Word") && !about.contains("approvals"),
        "{about}"
    );
    let id = "fact:style:Writes reports in Word";
    day.blueprint.act(id, "forget").unwrap();
    assert_eq!(day.blueprint.persona("herald"), "");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_third_request_becomes_a_playbook_that_starts() {
    let day = day();
    let request = "Write the weekly progress report";
    for n in 1..=4 {
        day.blueprint.ended(outcome(n, request));
        let memory = day.vault.memory().unwrap();
        assert_eq!(
            crafter_self::items(&memory).len(),
            usize::from(n >= 3),
            "{n}"
        );
    }
    let memory = day.vault.memory().unwrap();
    let proposal = crafter_self::items(&memory).remove(0);
    assert_eq!(
        (proposal.kind, proposal.title.as_str()),
        ("Playbook", "Weekly report")
    );
    let none = BTreeMap::new();
    assert!(day.blueprint.play("weekly report", &none).is_err());
    day.blueprint.act(&proposal.path, "accept").unwrap();
    let play = day.blueprint.play("weekly report", &none).unwrap();
    assert_eq!(play.plan.steps.len(), 2);
    assert!(
        play.playbook
            .starts_with("Hive/08-Playbooks/uni/weekly-report.md")
    );
    // The same run cannot be saved over it.
    assert!(day.blueprint.save_playbook("run-0004").is_err());
}

#[test]
fn the_journal_holds_no_titles() {
    let day = {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let _in = runtime.enter();
        day()
    };
    let mut journal = crafter_journal::Journal::new(day.paths.state.join("activity"), 5);
    let mut now = at("24T10:00:00");
    for _ in 0..3 {
        let seen = crafter_journal::look();
        let app = seen
            .program
            .map(|name| crafter_journal::app_name(&name, &[]));
        journal.look(&now, app.or(Some("Desktop".into()))).unwrap();
        now = now.checked_add(jiff::Span::new().seconds(5)).unwrap();
    }
    journal.close(now.time_zone()).unwrap();
    let file = day.paths.state.join("activity/2026-12-24.jsonl");
    for line in std::fs::read_to_string(file).unwrap().lines() {
        let span: Value = serde_json::from_str(line).unwrap();
        let names: Vec<_> = span
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(names, ["app", "end", "start"]);
    }
}
