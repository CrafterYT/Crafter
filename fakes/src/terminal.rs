//! A shell that only repeats what is typed.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crafter_core::Result;
use crafter_core::bus::EventBus;
use crafter_core::clock::{Clock, SystemClock};
use crafter_core::event::{Event, Fields, OutputLine};
use crafter_core::ids::{AgentId, SessionId};
use crafter_core::terminal::{
    Cell, Cursor, CursorShape, Key, Modifiers, Run, Screen, Select, Terminal, TerminalCommand,
};
use serde_json::json;

#[derive(Default)]
struct State {
    lines: Vec<String>,
    changed: Option<Box<dyn Fn() + Send + Sync>>,
    selected: bool,
}

pub(crate) struct FakeTerminal(Mutex<State>);

impl FakeTerminal {
    fn change(&self, change: impl FnOnce(&mut State)) {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        change(&mut state);
        if let Some(changed) = &state.changed {
            changed();
        }
    }
}

impl Terminal for FakeTerminal {
    fn screen(&self) -> Screen {
        let state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let run = |col: usize, text: &str, ink, paper, bold| Run {
            col,
            cells: text.chars().count(),
            text: text.into(),
            ink,
            paper,
            bold,
            italic: false,
            underline: false,
        };
        let row = |line: &String| match line.split_once("> ") {
            Some((place, typed)) => vec![
                run(0, place, 0x7F_D1A0, None, true),
                run(place.chars().count(), "> ", 0xE9_DDE1, None, false),
                run(
                    place.chars().count() + 2,
                    typed,
                    0xF2_C14E,
                    state.selected.then_some(0x4A_3740),
                    false,
                ),
            ],
            None => vec![run(0, line, 0xE9_DDE1, None, false)],
        };
        Screen {
            rows: state.lines.iter().map(row).collect(),
            cursor: state.lines.last().map(|line| Cursor {
                col: line.chars().count(),
                row: state.lines.len() - 1,
                cells: 1,
                shape: CursorShape::Block,
            }),
            scrolled: 0,
            history: 0,
        }
    }

    fn watch(&self, changed: Box<dyn Fn() + Send + Sync>) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .changed = Some(changed);
    }

    fn resize(&self, _: usize, _: usize) {}

    fn text(&self, text: &str, _: Modifiers) {
        self.change(|state| {
            if let Some(line) = state.lines.last_mut() {
                line.push_str(text);
            }
        });
    }

    fn key(&self, key: Key, _: Modifiers) {
        if key == Key::Enter {
            self.change(|state| state.lines.push(r"PS D:\Uni\DSA Project> ".into()));
        }
    }

    fn paste(&self, text: &str) {
        self.text(text, Modifiers::default());
    }

    fn wheel(&self, _: i32, _: Cell) {}
    fn follow(&self) {}

    fn select(&self, _: Cell, _: Select) {
        self.change(|state| state.selected = true);
    }

    fn select_to(&self, _: Cell) {}

    fn selected(&self) -> Option<String> {
        let state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        state.lines.last().filter(|_| state.selected).cloned()
    }

    fn deselect(&self) {
        self.change(|state| state.selected = false);
    }

    /// Text is waiting, so closing asks first.
    fn busy(&self) -> bool {
        let state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        state.lines.last().is_some_and(|line| !line.ends_with("> "))
    }
}

#[derive(Default)]
struct Tabs {
    open: BTreeMap<String, (Arc<FakeTerminal>, Fields)>,
    count: u32,
}

#[derive(Default)]
pub(crate) struct FakeTerminals(Mutex<Tabs>);

impl FakeTerminals {
    fn tabs(&self) -> MutexGuard<'_, Tabs> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn get(&self, id: &str) -> Option<Arc<dyn Terminal>> {
        Some(self.tabs().open.get(id)?.0.clone())
    }

    pub(crate) fn handle(&self, command: TerminalCommand, bus: &EventBus) -> Result<()> {
        match command {
            TerminalCommand::Open(kind) => {
                let mut tabs = self.tabs();
                tabs.count += 1;
                let id = format!("tab-{}", tabs.count);
                let fields = json!({"id": id, "title": kind.label(), "shell": kind.label(),
                    "cwd": r"D:\Uni\DSA Project", "state": "running", "zonesApply": false});
                let fields = fields.as_object().cloned().unwrap_or_default();
                let lines = vec![
                    "A pretend shell. It repeats what you type.".into(),
                    r"PS D:\Uni\DSA Project> ".into(),
                ];
                let terminal = FakeTerminal(Mutex::new(State {
                    lines,
                    ..State::default()
                }));
                tabs.open.insert(id, (Arc::new(terminal), fields.clone()));
                bus.publish(None, Event::TerminalTab(fields));
            }
            TerminalCommand::Close(id) => {
                if let Some((_, mut fields)) = self.tabs().open.remove(&id) {
                    fields.insert("state".into(), "closed".into());
                    bus.publish(None, Event::TerminalTab(fields));
                }
            }
            TerminalCommand::Watch(true) => {
                for (agent, lines) in SAMPLE {
                    let lines = lines.iter().map(|(kind, text)| OutputLine {
                        ts: SystemClock.now(),
                        kind: (*kind).into(),
                        text: (*text).into(),
                        redacted: false,
                    });
                    bus.publish(
                        None,
                        Event::OutputLines {
                            session: SessionId(format!("{agent}session")),
                            agent: AgentId((*agent).into()),
                            lines: lines.collect(),
                        },
                    );
                }
            }
            TerminalCommand::Watch(false) => {}
            TerminalCommand::SaveOutput(path) => {
                let _ = std::fs::write(path, "The output of the demo.");
            }
        }
        Ok(())
    }
}

type Said = (&'static str, &'static [(&'static str, &'static str)]);

const SAMPLE: &[Said] = &[
    ("king", &[("text", "Plan ready: 5 steps, 3 agents.")]),
    (
        "scout",
        &[
            ("cmd", r"Read D:\Uni\DSA Project\backend\records.h"),
            ("out", "struct Record { int id; std::string name; };"),
            ("ok", "Session finished."),
        ],
    ),
    (
        "builder-1",
        &[
            ("cmd", r"Edit D:\Uni\DSA Project\backend\search.cpp"),
            ("del", "- return -1;"),
            ("add", "+ return found == end ? -1 : int(found - begin);"),
            ("cmd", "$ cmake --build build"),
            (
                "err",
                "search.cpp(12): error C2065: 'found': undeclared identifier",
            ),
            ("held", r"edit D:\Uni\DSA Project\CMakeLists.txt"),
            ("denied", r"Read: D:\Finance is locked."),
        ],
    ),
];
