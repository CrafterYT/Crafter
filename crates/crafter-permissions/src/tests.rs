use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crafter_core::board::Board;
use crafter_core::bus::{EventBus, Subscription};
use crafter_core::clock::Clock;
use crafter_core::event::{Event, MessageKind, Zone};
use crafter_core::facade::ApprovalDecision;
use crafter_core::ids::{AgentId, MessageId, RunId};
use crafter_core::zones::{Lasts, Op, Outcome, Policy, ZonesCommand};
use jiff::{SignedDuration, Timestamp};
use proptest::prelude::*;
use tempfile::TempDir;

use crate::engine::{Book, Request, decide};
use crate::{Ask, Asker, Gate, Place, Verdict, expand, fsops, holds_secrets, is_sensitive};

struct Hands(Mutex<Timestamp>);

impl Clock for Hands {
    fn now(&self) -> Timestamp {
        *self.0.lock().unwrap()
    }
}

pub(crate) struct Bench {
    dir: TempDir,
    root: PathBuf,
    clock: Arc<Hands>,
    pub(crate) gate: Arc<Gate>,
    events: Subscription,
}

fn gate(dir: &Path, clock: Arc<Hands>) -> (Arc<Gate>, Subscription) {
    let bus = Arc::new(EventBus::new(clock.clone(), 256));
    let events = bus.subscribe();
    let gate = Gate::open(
        dir.join("config/permissions.json"),
        dir.join("state/grants.json"),
        &[dir.join("config"), dir.join("state")],
        clock,
        Arc::new(Board::new(bus)),
    );
    (Arc::new(gate), events)
}

pub(crate) fn bench(rules: &[(&str, Zone)]) -> Bench {
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let clock = Arc::new(Hands(Mutex::new("2026-12-25T10:00:00Z".parse().unwrap())));
    let (gate, events) = gate(dir.path(), clock.clone());
    for (path, zone) in rules {
        std::fs::create_dir_all(dir.path().join(path)).unwrap();
        rule(&gate, &dir.path().join(path), *zone);
    }
    Bench {
        dir,
        root,
        clock,
        gate,
        events,
    }
}

fn rule(gate: &Gate, path: &Path, zone: Zone) {
    let path = path.display().to_string();
    gate.handle(ZonesCommand::SetRule { path, zone }).unwrap();
}

pub(crate) fn builder() -> Asker {
    Asker {
        agent: AgentId("builder-1".into()),
        role: "builder".into(),
        run: Some(RunId("run-1".into())),
    }
}

impl Bench {
    pub(crate) fn at(&self, path: &str) -> String {
        self.dir.path().join(path).display().to_string()
    }

    fn ask(&self, op: Op, path: &str) -> Ask {
        Ask {
            who: builder(),
            op,
            path: self.at(path),
            base: None,
            reason: "because".into(),
        }
    }

    fn outcome(&self, op: Op, path: &str) -> Outcome {
        self.gate.check(&self.ask(op, path)).0.outcome
    }

    fn later(&self, minutes: i64) {
        *self.clock.0.lock().unwrap() += SignedDuration::from_mins(minutes);
    }

    pub(crate) fn card(&mut self) -> (MessageId, MessageKind) {
        while let Some(event) = self.events.try_recv() {
            if let Event::ChatAdd(card) = &event.unwrap().event {
                return (card.id.clone(), card.kind);
            }
        }
        panic!("no card");
    }

    /// Asks, answers the card, and returns what the agent hears.
    async fn answered(&mut self, ask: Ask, locked: bool, choice: ApprovalDecision) -> Verdict {
        let gate = self.gate.clone();
        let asking = tokio::spawn(async move {
            match locked {
                true => gate.request_access(ask, None).await,
                false => gate.authorise(ask).await,
            }
        });
        tokio::task::yield_now().await;
        let (card, _) = self.card();
        self.gate.answer(&card, choice).unwrap();
        asking.await.unwrap()
    }
}

fn read(text: &str) -> Place {
    Place::read(text, None).unwrap()
}

#[test]
fn one_place_has_one_name() {
    let place = read(r"D:\Vault\Notes\a.md");
    for same in [
        r"d:\vault\NOTES\A.MD",
        "D:/Vault/Notes/a.md",
        r"D:\\Vault\\\Notes\a.md\",
        r"D:\Vault\.\x\..\Notes\a.md",
        r"\\?\D:\Vault\Notes\a.md",
        r"D:\..\..\Vault\Notes\a.md",
    ] {
        assert_eq!(read(same), place, "{same}");
    }
    let base = read(r"D:\Vault");
    let at = |text| Place::read(text, Some(&base)).unwrap();
    assert_eq!(at(r"Notes\a.md"), place);
    assert_eq!(at(r"\Vault\Notes\a.md"), place);
    assert_eq!(at(r"..\Other").as_str(), r"D:\Other");
    assert_eq!(read(r"D:\Vault\..").as_str(), r"D:\");
    assert!(read(r"D:\").is_root() && !place.is_root());
}

#[test]
fn a_neighbour_with_a_longer_name_is_somewhere_else() {
    assert!(!read(r"D:\Vault").covers(&read(r"D:\VaultBackup\a.md")));
    assert!(!read(r"D:\Vault").covers(&read(r"D:\")));
    assert!(!read(r"D:\Vault").covers(&read(r"E:\Vault")));
    assert!(read(r"D:\").covers(&read(r"D:\Vault")));
}

#[test]
fn a_network_folder_is_its_own_root() {
    let share = read(r"\\server\share\a\b");
    assert!(read(r"\\SERVER\Share").covers(&share));
    assert!(read(r"\\?\UNC\server\share").covers(&share));
    assert!(read(r"\\server\share").is_root());
    assert!(!read(r"\\server\share2").covers(&share));
    assert_eq!(read(r"\\server\share\..\..").as_str(), r"\\server\share");
}

#[test]
fn what_cannot_be_understood_is_refused() {
    for text in [
        "",
        "   ",
        "a.txt",
        r"\a",
        "C:",
        "C:a.txt",
        "C:\\a\0b",
        "C:\\a\nb",
        r"\\.\PhysicalDrive0",
        r"\\?\GLOBALROOT\Device\x",
        r"\??\C:\a",
        r"\\?\C:\a\..\b",
        "//./COM1",
        r"\\server",
        r"\\localhost\C$\Users",
        r"\\127.0.0.1\admin$",
        r"C:\NUL",
        r"C:\a\con.txt",
        r"C:\COM1",
        r"C:\a\LPT9.log",
        r"C:\a\COM¹",
        r"C:\CONIN$",
        r"C:\a\aux .txt",
        r"C:\secret.txt.",
        r"C:\secret.txt ",
        r"C:\a.txt::$DATA",
        r"C:\a.txt:hidden",
        r"C:\a*\b",
        r"C:\a?.txt",
        r"\\?\C:\a/b",
        r"\\?\Volume{0}\a",
        r"C:\...\a",
    ] {
        assert!(Place::read(text, None).is_err(), "{text:?}");
        assert!(Place::resolve(text, None).is_err(), "{text:?}");
    }
    assert!(Place::read(r"C:\a\COM10\console.txt", None).is_ok());
}

#[test]
fn nothing_is_open_without_a_rule() {
    let bench = bench(&[]);
    for op in Op::ALL {
        assert_eq!(bench.outcome(op, "a.txt"), Outcome::Deny);
    }
}

#[test]
fn a_folder_follows_its_parent_until_it_has_its_own_rule() {
    let b = bench(&[
        ("open", Zone::Green),
        ("open/ask", Zone::Yellow),
        ("open/ask/shut", Zone::Red),
        ("open/ask/shut/free", Zone::Green),
    ]);
    assert_eq!(b.outcome(Op::Edit, "open/new/file.txt"), Outcome::Allow);
    assert_eq!(b.outcome(Op::Edit, "open/ask/file.txt"), Outcome::Ask);
    assert_eq!(b.outcome(Op::Read, "open/ask/file.txt"), Outcome::Allow);
    assert_eq!(b.outcome(Op::Read, "open/ask/shut/x"), Outcome::Deny);
    assert_eq!(b.outcome(Op::Run, "open/ask/shut/free"), Outcome::Allow);
    assert_eq!(b.outcome(Op::Read, "opening/x"), Outcome::Deny);
    let policy = Policy {
        yellow_reads_free: false,
        ..Policy::default()
    };
    b.gate.handle(ZonesCommand::SetPolicy(policy)).unwrap();
    assert_eq!(b.outcome(Op::Read, "open/ask/file.txt"), Outcome::Ask);
    b.gate
        .handle(ZonesCommand::RemoveRule(b.root("open/ask")))
        .unwrap();
    assert_eq!(b.outcome(Op::Edit, "open/ask/file.txt"), Outcome::Allow);
}

impl Bench {
    /// As the gate shows it.
    fn root(&self, path: &str) -> String {
        Place::resolve(&self.root.join(path).display().to_string(), None)
            .unwrap()
            .to_string()
    }
}

#[test]
fn deleting_a_folder_counts_as_deleting_what_is_in_it() {
    let b = bench(&[("open", Zone::Green), ("open/deep/shut", Zone::Red)]);
    assert_eq!(b.outcome(Op::Delete, "open/deep"), Outcome::Deny);
    assert_eq!(b.outcome(Op::Edit, "open/deep"), Outcome::Allow);
    assert_eq!(b.outcome(Op::Delete, "open/other"), Outcome::Allow);
    rule(&b.gate, &b.dir.path().join("open/deep/shut"), Zone::Yellow);
    assert_eq!(b.outcome(Op::Delete, "open"), Outcome::Ask);
}

#[test]
fn some_places_stay_locked_inside_green() {
    let b = bench(&[]);
    rule(&b.gate, b.dir.path(), Zone::Green);
    assert_eq!(b.outcome(Op::Read, "a.txt"), Outcome::Allow);
    for path in [
        "config/permissions.json",
        "state/index.db",
        ".ssh/id_rsa",
        "project/.claude/settings.json",
        "CONFIG/x",
    ] {
        assert_eq!(b.outcome(Op::Read, path), Outcome::Deny, "{path}");
        assert!(b.gate.check(&b.ask(Op::Read, path)).0.always, "{path}");
    }
    assert_eq!(
        b.outcome(Op::Delete, "."),
        Outcome::Deny,
        "holds Crafter's files"
    );
    let path = b.at("config/inside");
    let green = Zone::Green;
    let refused = b.gate.handle(ZonesCommand::SetRule { path, zone: green });
    assert!(refused.is_err());
}

fn link(from: &Path, to: &Path) {
    let done = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .args([from, to].map(|path| path.display().to_string().replace('/', "\\")))
        .output()
        .unwrap();
    assert!(done.status.success(), "{done:?}");
}

#[test]
fn a_link_is_where_it_leads() {
    let b = bench(&[("open", Zone::Green), ("shut", Zone::Red)]);
    let root = b.dir.path();
    std::fs::write(root.join("shut/secret.txt"), "x").unwrap();
    link(&root.join("open/door"), &root.join("shut"));
    link(&root.join("open/config"), &root.join("config"));
    assert_eq!(b.outcome(Op::Read, "open/door/secret.txt"), Outcome::Deny);
    assert_eq!(
        b.outcome(Op::Create, "open/door/not/yet.txt"),
        Outcome::Deny
    );
    assert_eq!(b.outcome(Op::Read, "open/config/x"), Outcome::Deny);
    std::fs::remove_dir_all(root.join("shut")).unwrap();
    let (decision, place) = b.gate.check(&b.ask(Op::Create, "open/door/new.txt"));
    assert_eq!(
        (decision.outcome, place),
        (Outcome::Deny, None),
        "a link into nothing"
    );
}

#[test]
fn short_names_and_missing_drives() {
    if let (Ok(long), true) = (
        std::fs::canonicalize(r"C:\Program Files"),
        Path::new(r"C:\PROGRA~1").exists(),
    ) {
        let long = Place::resolve(&long.display().to_string(), None).unwrap();
        assert_eq!(
            Place::resolve(r"C:\PROGRA~1\not there", None)
                .unwrap()
                .parent(),
            Some(long)
        );
    }
    let free = ('A'..='Z')
        .rev()
        .find(|d| !Path::new(&format!(r"{d}:\")).exists());
    if let Some(drive) = free {
        assert!(Place::resolve(&format!(r"{drive}:\a"), None).is_err());
    }
}

#[tokio::test]
async fn a_card_holds_the_agent_until_it_is_answered() {
    let mut b = bench(&[("ask", Zone::Yellow)]);
    let edit = b.ask(Op::Edit, "ask/a.txt");
    let waiting = {
        let (gate, ask) = (b.gate.clone(), edit.clone());
        tokio::spawn(async move { gate.authorise(ask).await })
    };
    tokio::task::yield_now().await;
    assert!(!waiting.is_finished());
    let (card, kind) = b.card();
    assert_eq!(kind, MessageKind::Approval);
    assert!(b.gate.answer(&card, ApprovalDecision::GrantOnce).is_err());
    b.gate.answer(&card, ApprovalDecision::ApproveOnce).unwrap();
    assert!(matches!(waiting.await.unwrap(), Verdict::Allowed(_)));
    assert!(
        b.gate.answer(&card, ApprovalDecision::Deny).is_err(),
        "only once"
    );
    assert_eq!(
        b.outcome(Op::Edit, "ask/a.txt"),
        Outcome::Ask,
        "once is once"
    );

    let denied = b
        .answered(edit.clone(), false, ApprovalDecision::Deny)
        .await;
    assert!(matches!(denied, Verdict::Denied(_)));

    let run = b
        .answered(edit.clone(), false, ApprovalDecision::AllowForRun)
        .await;
    assert!(matches!(run, Verdict::Allowed(_)));
    assert_eq!(b.outcome(Op::Edit, "ask/a.txt"), Outcome::Allow);
    assert_eq!(
        b.outcome(Op::Edit, "ask/b.txt"),
        Outcome::Ask,
        "this path only"
    );
    assert_eq!(
        b.outcome(Op::Delete, "ask/a.txt"),
        Outcome::Ask,
        "this kind only"
    );
    let mut other = edit;
    other.who.agent = AgentId("builder-2".into());
    assert_eq!(
        b.gate.check(&other).0.outcome,
        Outcome::Ask,
        "this agent only"
    );
    b.gate.end(&builder());
    assert_eq!(
        b.outcome(Op::Edit, "ask/a.txt"),
        Outcome::Ask,
        "ends with the run"
    );
}

#[tokio::test]
async fn an_agent_that_stops_takes_its_questions_along() {
    let b = bench(&[("ask", Zone::Yellow)]);
    let (gate, ask) = (b.gate.clone(), b.ask(Op::Edit, "ask/a.txt"));
    let waiting = tokio::spawn(async move { gate.authorise(ask).await });
    tokio::task::yield_now().await;
    b.gate.end(&builder());
    assert!(matches!(waiting.await.unwrap(), Verdict::Denied(_)));
}

#[tokio::test]
async fn a_rule_that_turned_red_beats_an_open_card() {
    let mut b = bench(&[("ask", Zone::Yellow)]);
    let (gate, ask) = (b.gate.clone(), b.ask(Op::Edit, "ask/a.txt"));
    let waiting = tokio::spawn(async move { gate.authorise(ask).await });
    tokio::task::yield_now().await;
    let (card, _) = b.card();
    rule(&b.gate, &b.dir.path().join("ask"), Zone::Red);
    b.gate.answer(&card, ApprovalDecision::AlwaysAllow).unwrap();
    assert!(matches!(waiting.await.unwrap(), Verdict::Denied(_)));
    assert!(b.gate.zones().remembered.is_empty());
}

#[tokio::test]
async fn remembered_decisions_are_for_yellow_only() {
    let mut b = bench(&[("ask", Zone::Yellow)]);
    let edit = b.ask(Op::Edit, "ask/a.txt");
    b.answered(edit.clone(), false, ApprovalDecision::AlwaysAllow)
        .await;
    let mut other = edit.clone();
    other.who.agent = AgentId("builder-2".into());
    other.who.run = None;
    assert_eq!(
        b.gate.check(&other).0.outcome,
        Outcome::Allow,
        "for the role"
    );
    other.who.role = "scout".into();
    assert_eq!(b.gate.check(&other).0.outcome, Outcome::Ask);
    assert!(matches!(b.gate.authorise(edit).await, Verdict::Allowed(_)));
    b.gate.close();
    let (again, _) = gate(b.dir.path(), b.clock.clone());
    let known = again.zones().remembered;
    assert_eq!((known.len(), known[0].used), (1, 1), "kept after a restart");

    for op in [Op::Delete, Op::Run] {
        let (gate, ask) = (b.gate.clone(), b.ask(op, "ask/a.txt"));
        let waiting = tokio::spawn(async move { gate.authorise(ask).await });
        tokio::task::yield_now().await;
        let (card, _) = b.card();
        assert!(b.gate.answer(&card, ApprovalDecision::AlwaysAllow).is_err());
        b.gate.answer(&card, ApprovalDecision::Deny).unwrap();
        waiting.await.unwrap();
    }
    rule(&b.gate, &b.dir.path().join("ask"), Zone::Red);
    assert_eq!(b.outcome(Op::Edit, "ask/a.txt"), Outcome::Deny);
    rule(&b.gate, &b.dir.path().join("ask"), Zone::Yellow);
    b.gate
        .handle(ZonesCommand::Forget(known[0].id.clone()))
        .unwrap();
    assert_eq!(b.outcome(Op::Edit, "ask/a.txt"), Outcome::Ask);
}

#[tokio::test]
async fn a_red_grant_ends_and_never_changes_the_rules() {
    let mut b = bench(&[("shut", Zone::Red)]);
    let rules = b.gate.zones().rules;
    let reading = b.ask(Op::Read, "shut/a.txt");
    assert!(matches!(
        b.gate.authorise(reading.clone()).await,
        Verdict::Denied(_)
    ));

    let once = b
        .answered(reading.clone(), true, ApprovalDecision::GrantOnce)
        .await;
    assert!(matches!(once, Verdict::Allowed(_)));
    assert_eq!(b.outcome(Op::Read, "shut/a.txt"), Outcome::Deny);

    let timed = b
        .answered(reading.clone(), true, ApprovalDecision::GrantReadOnly)
        .await;
    assert!(matches!(timed, Verdict::Allowed(_)));
    assert_eq!(b.outcome(Op::Read, "shut/a.txt"), Outcome::Allow);
    assert_eq!(
        b.outcome(Op::Edit, "shut/a.txt"),
        Outcome::Deny,
        "read-only"
    );
    b.later(14);
    let (again, _) = gate(b.dir.path(), b.clock.clone());
    assert_eq!(
        again.check(&reading).0.outcome,
        Outcome::Allow,
        "survives a restart"
    );
    b.later(1);
    assert_eq!(b.outcome(Op::Read, "shut/a.txt"), Outcome::Deny, "over");
    let (again, _) = gate(b.dir.path(), b.clock.clone());
    assert!(again.zones().grants.is_empty(), "dropped at the start");
    b.gate.sweep();
    assert!(b.gate.zones().grants.is_empty());

    b.answered(reading, true, ApprovalDecision::GrantReadOnly)
        .await;
    let id = b.gate.zones().grants[0].id.clone();
    b.gate.handle(ZonesCommand::Revoke(id)).unwrap();
    assert_eq!(
        b.outcome(Op::Read, "shut/a.txt"),
        Outcome::Deny,
        "taken back"
    );

    let writing = b.ask(Op::Edit, "shut/a.txt");
    let heard = b
        .answered(writing.clone(), true, ApprovalDecision::GrantReadOnly)
        .await;
    assert!(matches!(heard, Verdict::Denied(why) if why.contains("only reading")));
    let policy = Policy {
        red_grants_read_only: false,
        red_grant_lasts: Lasts::Run,
        ..Policy::default()
    };
    b.gate.handle(ZonesCommand::SetPolicy(policy)).unwrap();
    b.answered(writing, true, ApprovalDecision::GrantReadOnly)
        .await;
    assert_eq!(b.outcome(Op::Edit, "shut/a.txt"), Outcome::Allow);
    assert_eq!(b.gate.zones().rules, rules);
}

#[tokio::test]
async fn a_challenge_is_answered_once_and_only_with_less() {
    let mut b = bench(&[("shut", Zone::Red)]);
    let ask = b.ask(Op::Read, "shut/deep");
    let (gate, first) = (b.gate.clone(), ask.clone());
    let waiting = tokio::spawn(async move { gate.request_access(first, None).await });
    tokio::task::yield_now().await;
    let (card, kind) = b.card();
    assert_eq!(kind, MessageKind::Access);
    b.gate.challenge(&card, "Why all of it?").unwrap();
    let heard = waiting.await.unwrap();
    assert!(matches!(heard, Verdict::Challenged { question, .. } if question == "Why all of it?"));
    assert!(
        b.gate.challenge(&card, "And?").is_err(),
        "not before the answer"
    );

    let wider = b
        .gate
        .request_access(b.ask(Op::Read, "shut"), Some(card.clone()));
    assert!(matches!(wider.await, Verdict::Denied(_)));
    let more = b
        .gate
        .request_access(b.ask(Op::Edit, "shut/deep"), Some(card.clone()));
    assert!(matches!(more.await, Verdict::Denied(_)));
    let (gate, id) = (b.gate.clone(), card.clone());
    let narrower = b.ask(Op::Read, "shut/deep/a.txt");
    let waiting = tokio::spawn(async move { gate.request_access(narrower, Some(id)).await });
    tokio::task::yield_now().await;
    b.gate
        .answer(&card, ApprovalDecision::GrantReadOnly)
        .unwrap();
    assert!(matches!(waiting.await.unwrap(), Verdict::Allowed(_)));
    assert_eq!(b.outcome(Op::Read, "shut/deep/a.txt"), Outcome::Allow);
    assert_eq!(b.outcome(Op::Read, "shut/deep/b.txt"), Outcome::Deny);
}

#[tokio::test]
async fn what_is_always_locked_cannot_even_be_asked_for() {
    let b = bench(&[]);
    let verdict = b
        .gate
        .request_access(b.ask(Op::Read, "config/x"), None)
        .await;
    assert!(matches!(verdict, Verdict::Denied(_)));
}

#[test]
fn broken_rules_lock_everything_until_they_are_repaired() {
    let b = bench(&[("open", Zone::Green)]);
    rule(&b.gate, &b.dir.path().join("open"), Zone::Yellow);
    let file = b.dir.path().join("config/permissions.json");
    let good = std::fs::read_to_string(&file).unwrap();
    for bad in [
        "",
        "{",
        &good.replace("\"version\": 1", "\"version\": 2"),
        &good.replace("yellow", "blue"),
        &good.replace("\"rules\"", "\"rulez\""),
        r#"{"version":1,"rules":[{"path":"nowhere","zone":"green"}]}"#,
        r#"{"version":1,"rules":[{"path":"D:\\a","zone":"red"},{"path":"d:/A","zone":"green"}]}"#,
        r#"{"version":1,"rules":[],"remembered":[{"id":"1","role":"b","op":"run","path":"D:\\a"}]}"#,
    ] {
        std::fs::write(&file, bad).unwrap();
        let (gate, _) = gate(b.dir.path(), b.clock.clone());
        assert!(gate.zones().problem.is_some(), "{bad}");
        let (decision, _) = gate.check(&b.ask(Op::Read, "open/a.txt"));
        assert_eq!(decision.outcome, Outcome::Deny, "{bad}");
        let policy = ZonesCommand::SetPolicy(Policy::default());
        assert!(gate.handle(policy).is_err(), "does not overwrite it");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), bad);
        gate.handle(ZonesCommand::Repair).unwrap();
        assert_eq!(gate.zones().problem, None);
        assert_eq!(
            gate.zones().rules[0].zone,
            Zone::Green,
            "the version before"
        );
        let aside = b.dir.path().join("config/permissions.broken.json");
        assert_eq!(std::fs::read_to_string(aside).unwrap(), bad);
    }
}

#[test]
fn only_five_old_versions_are_kept() {
    let b = bench(&[]);
    for n in 0..9 {
        rule(&b.gate, &b.dir.path().join(format!("f{n}")), Zone::Green);
    }
    let files = std::fs::read_dir(b.dir.path().join("config")).unwrap();
    assert_eq!(files.count(), 6);
}

#[test]
fn file_work_asks_again_and_deleting_can_be_undone() {
    let b = bench(&[("open", Zone::Green), ("shut", Zone::Red)]);
    let trash = b.dir.path().join("open/.crafter-trash");
    let now = b.clock.now();
    let file = b.ask(Op::Edit, "open/new/a.txt");
    fsops::write(&b.gate, &file, b"one").unwrap();
    fsops::write(&b.gate, &file, b"two").unwrap();
    assert_eq!(fsops::read(&b.gate, &file, 100).unwrap(), b"two");
    assert_eq!(fsops::read(&b.gate, &file, 2).unwrap(), b"tw");
    let secret = b.ask(Op::Edit, "shut/a.txt");
    std::fs::write(b.at("shut/a.txt"), "x").unwrap();
    assert!(fsops::read(&b.gate, &secret, 100).is_err());
    assert!(fsops::write(&b.gate, &secret, b"y").is_err());
    assert!(fsops::delete(&b.gate, &secret, &trash, now).is_err());
    assert_eq!(std::fs::read(b.at("shut/a.txt")).unwrap(), b"x");

    let first = fsops::delete(&b.gate, &file, &trash, now).unwrap().unwrap();
    fsops::write(&b.gate, &file, b"three").unwrap();
    let second = fsops::delete(&b.gate, &file, &trash, now).unwrap().unwrap();
    assert_ne!(first, second);
    fsops::restore(&first).unwrap();
    assert_eq!(std::fs::read(b.at("open/new/a.txt")).unwrap(), b"two");
    assert!(fsops::restore(&second).is_err(), "never over a file");
    std::fs::create_dir_all(trash.join("mine")).unwrap();
    assert_eq!(fsops::purge(&trash, 30, now).unwrap(), 0);
    let later = now + SignedDuration::from_hours(24 * 32);
    assert_eq!(fsops::purge(&trash, 30, later).unwrap(), 1);
    assert!(trash.join("mine").exists());
}

#[test]
fn warnings_for_the_user() {
    assert!(is_sensitive(&read(r"C:\")));
    assert!(is_sensitive(&read(r"C:\Windows\System32")));
    let user = std::env::var("USERPROFILE").unwrap();
    assert_eq!(expand("~\\x"), format!("{user}\\x"));
    assert_eq!(expand("100%"), "100%");
    assert_eq!(expand("%NOT_THERE_%\\a"), "%NOT_THERE_%\\a");
    assert!(is_sensitive(&read(&user)));
    assert!(!is_sensitive(&read(&user).parent_join("Documents")));
    let b = bench(&[]);
    assert!(!holds_secrets(&read(&b.at("."))));
    std::fs::write(b.at(".env.example"), "").unwrap();
    assert!(!holds_secrets(&read(&b.at("."))));
    std::fs::write(b.at(".env"), "").unwrap();
    assert!(holds_secrets(&read(&b.at("."))));
}

impl Place {
    fn parent_join(&self, name: &str) -> Self {
        read(&format!(r"{self}\{name}"))
    }
}

fn name() -> impl Strategy<Value = String> {
    prop_oneof![
        Just("..".to_owned()),
        Just(".".to_owned()),
        Just("vault".to_owned()),
        Just("Vault".to_owned()),
        "[a-cA-CäÄß]{1,3}",
        "[ -~]{1,6}",
    ]
}

fn path() -> impl Strategy<Value = String> {
    let start = prop_oneof![
        8 => Just(r"D:\".to_owned()), 1 => Just(r"\\?\D:\".to_owned()),
        1 => Just(r"\\srv\share\".to_owned()), 1 => Just("d:/".to_owned()), 1 => "[ -~]{0,4}",
    ];
    let names = proptest::collection::vec(name(), 0..6);
    (start, names, prop_oneof![Just("\\"), Just("/")])
        .prop_map(|(start, names, mark)| start + &names.join(mark))
}

fn zone() -> impl Strategy<Value = Zone> {
    prop_oneof![Just(Zone::Green), Just(Zone::Yellow), Just(Zone::Red)]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 4000, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn any_text_is_a_plain_place_or_refused(text in prop_oneof![path(), any::<String>()]) {
        if let Ok(place) = Place::read(&text, None) {
            prop_assert_eq!(&Place::read(place.as_str(), None).unwrap(), &place, "stays the same");
            let names = place.as_str().split('\\').skip(1);
            prop_assert!(names.clone().all(|name| name != ".." && name != "."));
            prop_assert!(place.covers(&place));
            let upper = place.as_str().to_ascii_uppercase();
            let upper = Place::read(&upper, None).unwrap();
            prop_assert_eq!(&upper, &place);
            if let Some(parent) = place.parent() {
                prop_assert!(parent.covers(&place) && !place.covers(&parent));
            }
        }
    }

    #[test]
    fn the_deepest_rule_around_a_place_decides(
        rules in proptest::collection::vec((path(), zone()), 0..8), target in path(),
    ) {
        let mut book = Book::default();
        for (path, zone) in rules {
            if let Ok(place) = Place::read(&path, None)
                && book.rules.iter().all(|(at, _)| *at != place)
            {
                book.rules.push((place, zone));
            }
        }
        let Ok(place) = Place::read(&target, None) else { return Ok(()) };
        let mut expected = None;
        let mut at = Some(place.clone());
        while let (Some(here), None) = (&at, expected) {
            expected = book.rules.iter().find(|rule| rule.0 == *here).map(|rule| rule.1);
            at = here.parent();
        }
        let agent = AgentId("a".into());
        for op in [Op::Read, Op::Create, Op::Edit, Op::Run] {
            let request = Request { agent: &agent, role: "r", run: None, op, place: &place };
            let decision = decide(&request, &book, Timestamp::UNIX_EPOCH);
            prop_assert_eq!(decision.zone, expected.unwrap_or(Zone::Red));
            let free = decision.zone == Zone::Green || (decision.zone == Zone::Yellow && op == Op::Read);
            prop_assert_eq!(decision.outcome == Outcome::Allow, free);
        }
        // Deleting is never easier than editing.
        let ask = |op| decide(&Request { agent: &agent, role: "r", run: None, op, place: &place }, &book, Timestamp::UNIX_EPOCH).outcome;
        if ask(Op::Delete) == Outcome::Allow {
            prop_assert_eq!(ask(Op::Edit), Outcome::Allow);
        }
    }
}
