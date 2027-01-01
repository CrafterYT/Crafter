//! The Hand's tools for this PC (build spec, section 21.1). What waits for a yes is in
//! `crafter_pc::rules`.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crafter_config::Settings;
use crafter_pc::rules::{self, Rule};
use crafter_pc::{Control, Now, UserInput};
use crafter_permissions::{Asker, Gate};
use serde_json::{Value, json};

#[derive(Default)]
struct State {
    /// The controls as the Hand saw them, by window.
    seen: HashMap<isize, Vec<Control>>,
    /// Right after the Hand's own last step.
    last: Option<UserInput>,
}

#[derive(Default)]
pub(crate) struct Hand {
    pub(crate) enabled: bool,
    risky: Vec<String>,
    apps: BTreeMap<String, String>,
    state: Mutex<State>,
}

type Answer = Result<String, String>;

/// As MCP describes them.
pub(crate) fn tools() -> Vec<Value> {
    let tool = |name: &str, about: &str, fields: Value, needed: Value| {
        json!({"name": name, "description": about,
            "inputSchema": {"type": "object", "properties": fields, "required": needed}})
    };
    let text = |about: &str| json!({"type": "string", "description": about});
    let number = |about: &str| json!({"type": "integer", "description": about});
    let window = number("The number from pc_list_windows");
    let element = number("The number from pc_ui_elements");
    vec![
        tool(
            "pc_status",
            "Memory, battery and the app in front.",
            json!({}),
            json!([]),
        ),
        tool(
            "pc_list_apps",
            "The apps that can be opened.",
            json!({"like": text("A part of the name")}),
            json!([]),
        ),
        tool(
            "pc_open_app",
            "Open an app of this PC.",
            json!({"name": text("Its name")}),
            json!(["name"]),
        ),
        tool("pc_list_windows", "The open windows.", json!({}), json!([])),
        tool(
            "pc_focus_window",
            "Bring a window to the front.",
            json!({"window": window}),
            json!(["window"]),
        ),
        tool(
            "pc_ui_elements",
            "What is inside a window: names, roles, state.",
            json!({"window": window, "like": text("A part of the name or role")}),
            json!(["window"]),
        ),
        tool(
            "pc_click",
            "Click one element.",
            json!({"window": window, "element": element}),
            json!(["window", "element"]),
        ),
        tool(
            "pc_type",
            "Replace the text of a field.",
            json!({"window": window, "element": element, "text": text("The new text")}),
            json!(["window", "element", "text"]),
        ),
        tool(
            "pc_keys",
            "Press a key combination in a window.",
            json!({"window": window, "keys": text("Such as Ctrl+S or PageDown")}),
            json!(["window", "keys"]),
        ),
        tool(
            "pc_close_app",
            "Close a window. The user is asked.",
            json!({"window": window}),
            json!(["window"]),
        ),
        tool(
            "pc_power",
            "Lock, restart or shut down the PC.",
            json!({"action": {"type": "string", "enum": ["lock", "restart", "shutdown"]}}),
            json!(["action"]),
        ),
    ]
}

/// Herald opens apps itself. For the rest there is the Hand.
pub(crate) fn opens(tool: &str) -> bool {
    matches!(tool, "pc_list_apps" | "pc_open_app")
}

/// Work that may take a moment, away from the workers of tokio.
async fn away<T: Send + 'static>(
    work: impl FnOnce() -> crafter_core::Result<T> + Send + 'static,
) -> Result<T, String> {
    match tokio::task::spawn_blocking(work).await {
        Ok(done) => done.map_err(|error| error.to_string()),
        Err(_) => Err("Crafter failed at this.".into()),
    }
}

fn window(id: isize) -> Result<crafter_pc::Window, String> {
    let found = crafter_pc::windows().into_iter().find(|one| one.id == id);
    found.ok_or_else(|| "There is no such window. List the windows again.".into())
}

impl Hand {
    pub(crate) fn new(settings: &Settings) -> Self {
        Self {
            enabled: settings.pc.hand,
            risky: settings.pc.risky_words.clone(),
            apps: settings.pc.apps.clone(),
            state: Mutex::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Asks when the rule wants it.
    async fn follow(
        &self,
        gate: &Gate,
        who: &Asker,
        rule: Rule,
        detail: String,
        preview: String,
    ) -> Result<(), String> {
        match rule {
            Rule::Go => Ok(()),
            Rule::Never(reason) => Err(reason.into()),
            Rule::Hold => {
                let card = json!({"class": "risky", "classLabel": "Your PC",
                    "detail": detail, "preview": preview});
                let answer = gate.hold(who, card).await;
                // The click on the card is not the user taking over.
                self.state().last = Some(UserInput::look());
                answer
            }
        }
    }

    /// The PC belongs to the user first.
    async fn is_welcome(&self, gate: &Gate, who: &Asker) -> Result<(), String> {
        match crafter_pc::now() {
            Now::Free => {}
            Now::FullScreen => return Err("The user is in a full-screen app. Not now.".into()),
            Now::Locked => return Err("The PC is locked. Not now.".into()),
        }
        let last = self.state().last;
        if last.is_some_and(|last| UserInput::look().is_active_since(last)) {
            let detail = "go on, although you are using the mouse or the keyboard".to_owned();
            let preview = "The Hand paused, because you did something yourself.".to_owned();
            self.follow(gate, who, Rule::Hold, detail, preview).await?;
        }
        Ok(())
    }

    fn seen(&self, id: isize, index: usize) -> Result<Control, String> {
        let state = self.state();
        let control = state.seen.get(&id).and_then(|all| all.get(index));
        control
            .cloned()
            .ok_or_else(|| "Look at the elements of this window first.".into())
    }

    pub(crate) async fn call(&self, gate: &Gate, who: &Asker, tool: &str, input: &Value) -> Answer {
        if !self.enabled {
            return Err("The user has not switched on control of this PC. It is in Settings, PC and browser.".into());
        }
        let acts = !matches!(
            tool,
            "pc_status" | "pc_list_apps" | "pc_list_windows" | "pc_ui_elements"
        );
        if acts {
            self.is_welcome(gate, who).await?;
        }
        let done = self.act(gate, who, tool, input).await;
        if acts {
            self.state().last = Some(UserInput::look());
        }
        done
    }

    async fn act(&self, gate: &Gate, who: &Asker, tool: &str, input: &Value) -> Answer {
        let text = |name: &str| input[name].as_str().unwrap_or_default().to_owned();
        let id = input["window"].as_i64().unwrap_or_default() as isize;
        let element = input["element"].as_u64().map_or(usize::MAX, |n| n as usize);
        let like = text("like").to_lowercase();
        match tool {
            "pc_status" => {
                let front = crafter_pc::windows().into_iter().next();
                let free = crafter_process::free_memory().unwrap_or_default() >> 20;
                let battery = crafter_pc::battery();
                Ok(format!(
                    "In front: {}. Free memory: {free} MB. Battery: {}.",
                    front.map_or_else(|| "nothing".into(), |one| one.app),
                    battery.map_or_else(|| "none".into(), |percent| format!("{percent} %")),
                ))
            }
            "pc_list_apps" => {
                let own = self.apps.clone();
                let apps = away(move || Ok(crafter_pc::apps(&own))).await?;
                let names = apps.into_iter().map(|app| app.name);
                let names: Vec<_> = names
                    .filter(|name| name.to_lowercase().contains(&like))
                    .take(200)
                    .collect();
                Ok(names.join("\n"))
            }
            "pc_open_app" => {
                let (own, name) = (self.apps.clone(), text("name"));
                let apps = away(move || Ok(crafter_pc::apps(&own))).await?;
                let app = crafter_pc::find(&apps, &name).filter(|_| !name.is_empty());
                let app = app.cloned().ok_or(
                    "This app is not in the list. The user can add it in Settings, PC and browser.",
                )?;
                let rule = match rules::is_risky(&app.name, &self.risky) {
                    true => Rule::Hold,
                    false => Rule::Go,
                };
                let detail = format!("open {}", app.name);
                let preview = app.path.display().to_string();
                self.follow(gate, who, rule, detail.clone(), preview)
                    .await?;
                away(move || crafter_pc::open(&app)).await?;
                Ok(format!("{detail}: done."))
            }
            "pc_list_windows" => {
                let windows = crafter_pc::windows().into_iter();
                Ok(windows
                    .map(|one| format!("{} {} | {}\n", one.id, one.app, one.title))
                    .collect())
            }
            "pc_ui_elements" => {
                let window = window(id)?;
                if let Rule::Never(reason) = rules::window(&window.app) {
                    return Err(reason.into());
                }
                let controls = away(move || crafter_pc::controls(id)).await?;
                let lines = controls.iter().enumerate().filter(|(_, one)| {
                    one.name.to_lowercase().contains(&like) || one.role.contains(&like)
                });
                let lines = lines.map(|(index, one)| {
                    let state = match (one.password, one.enabled) {
                        (true, _) => ", password field",
                        (_, false) => ", off",
                        _ => "",
                    };
                    format!("{index} {} \"{}\"{state}\n", one.role, one.name)
                });
                let lines: String = lines.collect();
                self.state().seen.insert(id, controls);
                Ok(lines)
            }
            "pc_focus_window" => {
                let window = window(id)?;
                self.follow(
                    gate,
                    who,
                    rules::window(&window.app),
                    String::new(),
                    String::new(),
                )
                .await?;
                away(move || crafter_pc::focus(id)).await?;
                Ok("It is in front.".into())
            }
            "pc_click" => {
                let (window, control) = (window(id)?, self.seen(id, element)?);
                let rule = rules::click(&window.app, &control, &self.risky);
                let name = match control.name.trim() {
                    "" => "something without a name",
                    name => name,
                };
                let detail = format!("click \"{name}\" in {}", window.app);
                let preview = format!("{} \"{name}\"\nWindow: {}", control.role, window.title);
                self.follow(gate, who, rule, detail, preview).await?;
                away(move || crafter_pc::click(id, element, &control)).await?;
                Ok("Clicked. Look at the window again.".into())
            }
            "pc_type" => {
                let (window, control) = (window(id)?, self.seen(id, element)?);
                let typed = text("text");
                let rule = rules::typing(&window.app, &control, &typed);
                let detail = format!("type into {}", window.app);
                let preview = format!("Into \"{}\":\n{typed}", control.name);
                self.follow(gate, who, rule, detail, preview).await?;
                away(move || crafter_pc::type_text(id, element, &control, &typed)).await?;
                Ok("Typed.".into())
            }
            "pc_keys" => {
                let (window, keys) = (window(id)?, text("keys"));
                let rule = rules::keys(&window.app, &keys);
                let detail = format!("press {keys} in {}", window.app);
                self.follow(gate, who, rule, detail, window.title).await?;
                away(move || crafter_pc::keys(id, &keys)).await?;
                Ok("Pressed.".into())
            }
            "pc_close_app" => {
                let window = window(id)?;
                let detail = format!("close {}", window.app);
                self.follow(gate, who, Rule::Hold, detail, window.title)
                    .await?;
                away(move || crafter_pc::close(id)).await?;
                Ok("Asked it to close.".into())
            }
            "pc_power" => match text("action").as_str() {
                "lock" => away(crafter_pc::lock).await.map(|()| "Locked.".into()),
                action @ ("restart" | "shutdown") => {
                    let detail = format!("{action} this PC in 30 seconds");
                    let preview = "Unsaved work in other apps can be lost.".to_owned();
                    self.follow(gate, who, Rule::Hold, detail, preview).await?;
                    let action = action.to_owned();
                    away(move || crafter_pc::power(&action)).await?;
                    Ok("It happens in 30 seconds.".into())
                }
                _ => Err("Actions: lock, restart, shutdown.".into()),
            },
            _ => Err(format!("{tool} is not one of your tools.")),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use crafter_config::{Paths, load_settings};
    use crafter_core::board::Board;
    use crafter_core::bus::EventBus;
    use crafter_core::clock::SystemClock;
    use crafter_core::event::{ChatMessage, Fields};
    use crafter_core::facade::ApprovalDecision;
    use crafter_core::ids::AgentId;

    use super::*;

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "opens a small window beside the screen; needs cargo build -p crafter-fakes"]
    async fn the_hand_clicks_what_is_safe_and_asks_for_the_rest() {
        let test = std::env::current_exe().unwrap();
        let mut folders = test.ancestors();
        let built = folders.find(|folder| folder.join("pretend.exe").is_file());
        let program = built.unwrap().join("pretend.exe");
        let log = program.with_extension("log");
        let _ = std::fs::remove_file(&log);

        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::under(dir.path());
        let mut settings = load_settings(&paths.settings()).unwrap();
        let name = program.display().to_string();
        settings.pc.apps.insert("Pretend".into(), name);
        let bus = Arc::new(EventBus::new(Arc::new(SystemClock), 64));
        let board = Arc::new(Board::new(bus));
        let gate = Arc::new(crate::zones::open(&paths, board.clone()));
        let who = Asker {
            agent: AgentId("hand-1".into()),
            role: "hand".into(),
            run: None,
        };
        settings.pc.hand = false;
        let off = Hand::new(&settings);
        assert!(
            off.call(&gate, &who, "pc_list_windows", &json!({}))
                .await
                .is_err()
        );
        settings.pc.hand = true;
        let hand = Hand::new(&settings);
        let run = async |tool: &str, input: Value| {
            // Whoever uses this PC during the test is not the user of this Hand.
            hand.state().last = None;
            hand.call(&gate, &who, tool, &input).await
        };
        if crafter_pc::now() != Now::Free {
            println!("skipped: something fills the screen");
            return;
        }
        assert!(
            run("pc_open_app", json!({"name": "C:/x.exe"}))
                .await
                .is_err()
        );
        run("pc_open_app", json!({"name": "Pretend"}))
            .await
            .unwrap();
        let mut id = None;
        for _ in 0..100 {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let list = run("pc_list_windows", json!({})).await.unwrap();
            let line = list.lines().find(|line| line.contains("| Pretend app"));
            id = line.and_then(|line| line.split(' ').next()?.parse::<i64>().ok());
            if id.is_some() {
                break;
            }
        }
        let id = id.unwrap();
        let seen = run("pc_ui_elements", json!({"window": id})).await.unwrap();
        println!("{seen}");
        let find = |what: &str| -> u64 {
            let line = seen.lines().find(|line| line.contains(what)).unwrap();
            line.split(' ').next().unwrap().parse().unwrap()
        };
        let click = |what: &str| json!({"window": id, "element": find(what)});
        run("pc_click", click("\"Next\"")).await.unwrap();

        let secret = json!({"window": id, "element": find("password field"), "text": "x"});
        let refused = run("pc_type", secret).await.unwrap_err();
        assert!(refused.contains("Passwords"), "{refused}");
        let fields: Vec<_> = seen
            .lines()
            .filter(|line| line.contains(" edit ") && !line.contains("password"))
            .collect();
        let field: u64 = fields[0].split(' ').next().unwrap().parse().unwrap();
        let typed = json!({"window": id, "element": field, "text": "Hello"});
        run("pc_type", typed).await.unwrap();

        // Risky: once no, once yes.
        for (answer, allowed) in [
            (ApprovalDecision::Deny, false),
            (ApprovalDecision::ApproveOnce, true),
        ] {
            let input = click("\"Send all\"");
            let waiting = run("pc_click", input);
            let decide = async {
                loop {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    let mut all = Fields::new();
                    board.load(&mut all);
                    let cards = all.remove("messages").unwrap();
                    let cards: Vec<ChatMessage> = serde_json::from_value(cards).unwrap();
                    let card = cards.iter().find(|card| card.fields["status"] == "pending");
                    let Some(card) = card else { continue };
                    let preview = card.fields["preview"].as_str().unwrap();
                    assert!(preview.contains("Send all"), "{preview}");
                    let sent = std::fs::read_to_string(&log).unwrap().contains("Send all");
                    assert!(!sent);
                    return gate.answer(&card.id, answer).unwrap();
                }
            };
            let (done, ()) = tokio::join!(waiting, decide);
            assert_eq!(done.is_ok(), allowed, "{done:?}");
        }
        crafter_pc::close(id as isize).unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        let clicked = std::fs::read_to_string(&log).unwrap();
        assert_eq!(clicked, "clicked Next\nclicked Send all\n");
    }
}
