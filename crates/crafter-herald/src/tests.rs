use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crafter_core::board::Board;
use crafter_core::bus::EventBus;
use crafter_core::clock::SystemClock;
use crafter_core::event::{ChatMessage, Fields, MessageKind};
use crafter_core::ids::{MessageId, SessionId};
use crafter_core::{ErrorClass, Result};
use crafter_runtime::RuntimeEvent;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::{Choice, Exchange, Handoff, Herald, Host, Options, Origin, Proposal, Start};

#[derive(Default)]
struct Pretend {
    started: Vec<(String, Option<String>, bool)>,
    sent: Vec<String>,
    stopped: usize,
    /// What each new session says in its turns.
    turns: VecDeque<Vec<RuntimeEvent>>,
    open: Option<mpsc::Sender<RuntimeEvent>>,
    kept: Vec<Exchange>,
    handed: Vec<Handoff>,
    facts: Vec<(String, String, Origin)>,
    full: bool,
    private: bool,
}

#[derive(Default)]
struct PretendHost(Mutex<Pretend>);

impl PretendHost {
    fn next(&self) {
        let mut all = self.0.lock().unwrap();
        let turn = all.turns.pop_front().expect("a turn");
        let open = all.open.clone().unwrap();
        for event in turn {
            open.try_send(event).unwrap();
        }
    }
}

#[async_trait::async_trait]
impl Host for PretendHost {
    async fn start(&self, start: Start) -> Result<(SessionId, mpsc::Receiver<RuntimeEvent>)> {
        let (sender, receiver) = mpsc::channel(100);
        {
            let mut all = self.0.lock().unwrap();
            assert!(
                start
                    .instructions
                    .starts_with("You are the voice of Crafter Hive")
            );
            all.started
                .push((start.prompt, start.resume, start.private));
            all.open = Some(sender);
        }
        self.next();
        Ok((SessionId("s".into()), receiver))
    }

    async fn send(&self, _: &SessionId, message: String) -> Result<()> {
        self.0.lock().unwrap().sent.push(message);
        self.next();
        Ok(())
    }

    async fn stop(&self, _: &SessionId) {
        let mut all = self.0.lock().unwrap();
        all.open = None;
        all.stopped += 1;
    }

    fn has_room(&self) -> bool {
        !std::mem::take(&mut self.0.lock().unwrap().full)
    }

    fn choice(&self) -> Choice {
        Choice::default()
    }

    fn is_private(&self) -> bool {
        self.0.lock().unwrap().private
    }

    fn about_user(&self) -> String {
        "Likes short answers.".into()
    }

    fn last_day(&self) -> String {
        String::new()
    }

    fn keep(&self, exchange: Exchange) {
        self.0.lock().unwrap().kept.push(exchange);
    }

    fn remember(&self, section: &str, text: &str, origin: Origin) -> Result<()> {
        let fact = (section.to_owned(), text.to_owned(), origin);
        self.0.lock().unwrap().facts.push(fact);
        Ok(())
    }

    async fn hand_over(&self, handoff: Handoff) -> Result<()> {
        self.0.lock().unwrap().handed.push(handoff);
        Ok(())
    }
}

struct Setup {
    host: Arc<PretendHost>,
    board: Arc<Board>,
    herald: Herald,
    _dir: tempfile::TempDir,
}

fn setup(keep_warm: bool, turns: Vec<Vec<RuntimeEvent>>) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let host = Arc::new(PretendHost::default());
    host.0.lock().unwrap().turns = turns.into();
    let bus = Arc::new(EventBus::new(Arc::new(SystemClock), 256));
    let board = Arc::new(Board::new(bus));
    let options = Options {
        keep_warm,
        idle_close: Duration::from_secs(600),
        state: dir.path().join("herald.json"),
    };
    let herald = Herald::new(host.clone(), board.clone(), Arc::new(SystemClock), options);
    Setup {
        host,
        board,
        herald,
        _dir: dir,
    }
}

impl Setup {
    fn messages(&self) -> Vec<ChatMessage> {
        let mut all = Fields::new();
        self.board.load(&mut all);
        serde_json::from_value(all["messages"].clone()).unwrap()
    }

    /// Waits until Herald is quiet again after `count` answers or errors.
    async fn quiet(&self, count: usize) -> Vec<ChatMessage> {
        loop {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let all = self.messages();
            let ended = |m: &&ChatMessage| matches!(m.kind, MessageKind::Text | MessageKind::Error);
            let mut now = Fields::new();
            self.board.load(&mut now);
            if all.iter().filter(ended).count() >= count && now["presence"]["phase"] != "speaking" {
                return all;
            }
        }
    }
}

fn says(session: &str, words: &[&str]) -> Vec<RuntimeEvent> {
    let mut turn = vec![RuntimeEvent::SessionId(session.into())];
    turn.extend(
        words
            .iter()
            .map(|word| RuntimeEvent::TextDelta((*word).into())),
    );
    turn.push(RuntimeEvent::Text(words.concat()));
    turn.push(RuntimeEvent::Finished {
        result: words.concat(),
    });
    turn
}

fn text(message: &ChatMessage) -> &str {
    message.fields["text"].as_str().unwrap()
}

#[tokio::test(start_paused = true)]
async fn a_warm_session_answers_again_and_closes_when_idle() {
    let turns = vec![
        says("c1", &["Hel", "lo"]),
        says("c1", &["Again"]),
        says("c1", &["Back"]),
    ];
    let setup = setup(true, turns);
    setup.herald.say("Hi");
    let all = setup.quiet(1).await;
    let kinds: Vec<_> = all.iter().map(|m| m.kind).collect();
    assert_eq!(kinds, [MessageKind::User, MessageKind::Text]);
    assert_eq!(text(&all[1]).trim_end(), "Hello");
    setup.herald.say("And?");
    setup.quiet(2).await;
    {
        let host = setup.host.0.lock().unwrap();
        assert_eq!(
            (host.started.len(), host.sent.len(), host.stopped),
            (1, 1, 0)
        );
        assert!(host.started[0].0.contains("The hive is idle."));
        assert!(host.started[0].0.ends_with("\n\nHi"));
        assert_eq!(host.kept[0].reply, "Hello");
    }
    tokio::time::sleep(Duration::from_secs(700)).await;
    assert_eq!(setup.host.0.lock().unwrap().stopped, 1);
    // The next message goes on with the conversation of the day.
    setup.herald.say("Still there?");
    setup.quiet(3).await;
    assert_eq!(
        setup.host.0.lock().unwrap().started[1].1.as_deref(),
        Some("c1")
    );
}

#[tokio::test(start_paused = true)]
async fn a_lost_conversation_starts_anew_and_a_missing_sign_in_is_said_once() {
    let failed = |class, message: &str| {
        vec![RuntimeEvent::Failed {
            class,
            message: message.into(),
        }]
    };
    let turns = vec![
        says("c1", &["One"]),
        failed(ErrorClass::AgentFailure, "No conversation found"),
        says("c2", &["Two"]),
        failed(ErrorClass::AuthenticationFailure, "Not signed in"),
    ];
    let setup = setup(false, turns);
    for (n, question) in ["a", "b", "c"].into_iter().enumerate() {
        setup.herald.say(question);
        setup.quiet(n + 1).await;
    }
    let all = setup.messages();
    let last = all.last().unwrap();
    assert_eq!(
        (last.kind, &last.fields["title"]),
        (MessageKind::Error, &json!("Not signed in"))
    );
    let resumed: Vec<_> = {
        let host = setup.host.0.lock().unwrap();
        host.started.iter().map(|s| s.1.clone()).collect()
    };
    let some = |id: &str| Some(id.to_owned());
    assert_eq!(resumed, [None, some("c1"), None, some("c2")]);
}

#[tokio::test(start_paused = true)]
async fn private_talk_is_never_kept() {
    let setup = setup(
        true,
        vec![says("c1", &["A"]), says("p", &["B"]), says("c1", &["C"])],
    );
    setup.herald.say("one");
    setup.quiet(1).await;
    setup.host.0.lock().unwrap().private = true;
    setup.herald.say("secret");
    setup.quiet(2).await;
    setup.host.0.lock().unwrap().private = false;
    setup.herald.say("three");
    setup.quiet(3).await;
    let host = setup.host.0.lock().unwrap();
    let kept: Vec<_> = host.kept.iter().map(|e| e.user.as_str()).collect();
    assert_eq!(kept, ["one", "three"]);
    let started: Vec<_> = host.started.iter().map(|s| (s.1.as_deref(), s.2)).collect();
    assert_eq!(started, [(None, false), (None, true), (Some("c1"), false)]);
}

fn card(all: &[ChatMessage], kind: MessageKind) -> (MessageId, Value) {
    let card = all.iter().rev().find(|m| m.kind == kind).unwrap();
    (card.id.clone(), json!(card.fields))
}

#[tokio::test(start_paused = true)]
async fn handoffs_need_the_users_words_or_a_click() {
    let setup = setup(true, Vec::new());
    let handoff = json!({"title": "Search", "goal": "Add a search"});
    setup.herald.propose("handoff", &handoff).unwrap();
    setup.herald.offer_now("How would a search work?");
    let (id, fields) = card(&setup.messages(), MessageKind::Handoff);
    assert_eq!(fields["status"], "pending");
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert!(setup.host.0.lock().unwrap().handed.is_empty());
    assert!(setup.herald.act(&id, "send").await.unwrap().is_none());
    assert!(setup.herald.act(&id, "send").await.is_err());
    assert_eq!(setup.host.0.lock().unwrap().handed.len(), 1);

    setup.herald.propose("handoff", &handoff).unwrap();
    setup.herald.offer_now("Add a search");
    let (id, fields) = card(&setup.messages(), MessageKind::Handoff);
    assert_eq!(fields["status"], "undo");
    setup.herald.act(&id, "undo").await.unwrap();
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(setup.host.0.lock().unwrap().handed.len(), 1);

    setup.herald.propose("handoff", &handoff).unwrap();
    setup.herald.offer_now("Add a search");
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(setup.host.0.lock().unwrap().handed.len(), 2);

    let remind = json!({"when": "at 17:00", "text": "call"});
    setup.herald.propose("reminder", &remind).unwrap();
    setup.herald.offer_now("x");
    let (id, _) = card(&setup.messages(), MessageKind::Chips);
    let done = setup.herald.act(&id, "0").await.unwrap();
    assert!(matches!(done, Some(Proposal::Remind { .. })));
    assert!(setup.herald.act(&id, "0").await.is_err());
    assert_eq!(
        card(&setup.messages(), MessageKind::Chips).1["items"][0]["state"],
        "done"
    );
}

#[tokio::test(start_paused = true)]
async fn it_waits_for_memory_and_tells_so() {
    let setup = setup(true, vec![says("c", &["A"])]);
    setup.host.0.lock().unwrap().full = true;
    setup.herald.say("Hi");
    tokio::time::sleep(Duration::from_millis(500)).await;
    let mut now = Fields::new();
    setup.board.load(&mut now);
    assert_eq!(now["presence"]["caption"], "Waiting for memory");
    setup.quiet(1).await;
}
