//! Everything the sessions do, line by line (build spec, section 42.2). The window gets it
//! only while it shows it.

use std::collections::VecDeque;
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crafter_core::bus::EventBus;
use crafter_core::clock::{Clock, SystemClock};
use crafter_core::event::{Event, MessageKind, OutputLine};
use crafter_core::ids::{AgentId, SessionId};
use crafter_core::redact::Redactor;
use crafter_core::{CrafterError, Result};
use crafter_runtime::RuntimeEvent;
use serde_json::Value;

/// Lines that belong together are sent together.
const PAUSE: Duration = Duration::from_millis(100);

struct Entry {
    session: SessionId,
    agent: AgentId,
    line: OutputLine,
}

#[derive(Default)]
struct State {
    lines: VecDeque<Entry>,
    watched: bool,
    /// How many of the newest lines the window does not have yet.
    unsent: usize,
}

pub(crate) struct OutputLog {
    bus: Arc<EventBus>,
    redactor: Arc<Redactor>,
    keep: usize,
    state: Mutex<State>,
}

impl OutputLog {
    pub(crate) fn new(bus: Arc<EventBus>, redactor: Arc<Redactor>, keep: usize) -> Self {
        Self {
            bus,
            redactor,
            keep,
            state: Mutex::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Needs a running tokio.
    pub(crate) fn add(
        self: &Arc<Self>,
        session: &SessionId,
        agent: &AgentId,
        kind: &str,
        text: &str,
    ) {
        let now = SystemClock.now();
        let mut state = self.state();
        let before = state.unsent;
        for text in text.lines() {
            let clean = self.redactor.redact(text);
            state.lines.push_back(Entry {
                session: session.clone(),
                agent: agent.clone(),
                line: OutputLine {
                    ts: now,
                    kind: kind.to_owned(),
                    redacted: clean != text,
                    text: clean.into_owned(),
                },
            });
            state.unsent += 1;
        }
        let extra = state.lines.len().saturating_sub(self.keep);
        state.lines.drain(..extra);
        state.unsent = state.unsent.min(state.lines.len());
        if state.watched && before == 0 && state.unsent > 0 {
            let log = Arc::clone(self);
            tokio::spawn(async move {
                tokio::time::sleep(PAUSE).await;
                log.send(&mut log.state());
            });
        }
    }

    fn send(&self, state: &mut State) {
        let start = state.lines.len() - std::mem::take(&mut state.unsent);
        let mut lines = state.lines.range(start..).peekable();
        while let Some(first) = lines.next() {
            let mut group = vec![first.line.clone()];
            let same = |next: &&Entry| next.session == first.session && next.agent == first.agent;
            while let Some(next) = lines.next_if(same) {
                group.push(next.line.clone());
            }
            self.bus.publish(
                None,
                Event::OutputLines {
                    session: first.session.clone(),
                    agent: first.agent.clone(),
                    lines: group,
                },
            );
        }
    }

    /// The window opens or leaves the view. When it comes, it gets all there is.
    pub(crate) fn watch(&self, on: bool) {
        let mut state = self.state();
        state.watched = on;
        if on {
            state.unsent = state.lines.len();
            self.send(&mut state);
        }
    }

    pub(crate) fn save(&self, path: &Path) -> Result<()> {
        let failed =
            |e: std::io::Error| CrafterError::app("The output was not saved.").with_source(e);
        let mut file = std::io::BufWriter::new(std::fs::File::create(path).map_err(failed)?);
        for Entry { line, .. } in &self.state().lines {
            writeln!(file, "{}", line.text).map_err(failed)?;
        }
        file.flush().map_err(failed)
    }

    /// Questions to the user are part of what happens.
    pub(crate) fn note(self: &Arc<Self>, event: &Event) {
        let Event::ChatAdd(message) = event else {
            return;
        };
        let field = |name: &str| message.fields.get(name).and_then(Value::as_str);
        if matches!(message.kind, MessageKind::Approval | MessageKind::Access) {
            let text = |name| field(name).unwrap_or_default();
            let agent = AgentId(field("agent").unwrap_or("crafter").to_owned());
            let line = format!("{} {}", text("action"), text("path"));
            let line = format!("Waiting for your permission: {line}");
            self.print(&SessionId(String::new()), &agent, "held", &line);
        }
    }

    /// Says who it is when somebody else comes to speak.
    fn print(self: &Arc<Self>, session: &SessionId, agent: &AgentId, kind: &str, text: &str) {
        let same = {
            let state = self.state();
            state.lines.back().is_some_and(|last| last.agent == *agent)
        };
        if !same {
            self.add(session, agent, "who", &format!("\n[{agent}]"));
        }
        self.add(session, agent, kind, text);
    }

    /// Writes down what a session does, as Claude Code prints it.
    pub(crate) fn event(
        self: &Arc<Self>,
        session: &SessionId,
        agent: &AgentId,
        event: &RuntimeEvent,
    ) {
        let (kind, text) = match event {
            RuntimeEvent::Text(text) => ("text", block(text)),
            RuntimeEvent::ToolCall { tool, input, .. } => ("cmd", call(tool, input)),
            RuntimeEvent::ToolResult { ok, output, .. } => {
                (if *ok { "out" } else { "err" }, result(output))
            }
            RuntimeEvent::Ready { failed_servers, .. } if !failed_servers.is_empty() => (
                "err",
                block(&format!("MCP server failed: {}", failed_servers.join(", "))),
            ),
            RuntimeEvent::Failed { message, .. } => ("err", block(message)),
            RuntimeEvent::Truncated => ("err", block("The rest of the output is left out.")),
            _ => return,
        };
        self.print(session, agent, kind, &text);
    }
}

/// The first line behind a mark, the others below its text.
fn marked(mark: &str, below: &str, text: &str) -> String {
    let mut lines = text.trim_end().lines();
    let mut all = format!("{mark}{}", lines.next().unwrap_or("(No content)"));
    for line in lines {
        all.push_str(&format!("\n{below}{line}"));
    }
    all
}

fn block(text: &str) -> String {
    marked("\n\u{25cf} ", "  ", text)
}

fn result(text: &str) -> String {
    marked("  \u{23bf}  ", "     ", text)
}

fn call(tool: &str, input: &Value) -> String {
    let text = |name: &str| input[name].as_str().unwrap_or_default();
    let (name, given) = match tool {
        "Bash" | "PowerShell" => (tool, text("command")),
        "Edit" => ("Update", text("file_path")),
        "Write" | "Read" => (tool, text("file_path")),
        "WebFetch" => ("Fetch", text("url")),
        "WebSearch" => ("Web Search", text("query")),
        _ => {
            let is_empty = input.as_object().is_none_or(serde_json::Map::is_empty);
            let given = if is_empty {
                String::new()
            } else {
                input.to_string()
            };
            return block(&format!("{tool}({given})"));
        }
    };
    let mut all = block(&format!("{name}({given})"));
    for (sign, part) in [
        ('-', text("old_string")),
        ('+', text("new_string")),
        ('+', if tool == "Write" { text("content") } else { "" }),
    ] {
        for line in part.lines() {
            all.push_str(&format!("\n     {sign} {line}"));
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test(start_paused = true)]
    async fn lines_are_grouped_and_only_sent_while_watched() {
        let bus = Arc::new(EventBus::new(Arc::new(SystemClock), 16));
        let mut events = bus.subscribe();
        let redactor = Arc::new(Redactor::new(["hunter2".to_owned()]));
        let log = Arc::new(OutputLog::new(bus, redactor, 3));
        let (session, agent) = (SessionId("s".into()), AgentId("scout".into()));
        let add = |text: &str| log.add(&session, &agent, "text", text);
        add("one\ntwo");
        tokio::time::sleep(PAUSE * 2).await;
        assert!(events.try_recv().is_none());

        let mut got = || match events.try_recv().map(|e| e.unwrap().event.clone()) {
            Some(Event::OutputLines { lines, .. }) => lines.into_iter().map(|l| l.text).collect(),
            _ => Vec::new(),
        };
        log.watch(true);
        assert_eq!(got(), ["one", "two"]);
        add("three");
        add("the password hunter2");
        tokio::time::sleep(PAUSE * 2).await;
        let lines = got();
        assert_eq!(lines[0], "three");
        assert!(!lines[1].contains("hunter2"));
        log.watch(false);
        log.watch(true);
        assert_eq!(got().len(), 3);
    }

    #[test]
    fn it_looks_as_claude_code_prints_it() {
        let input = json!({"file_path": "a.rs", "old_string": "a\nb", "new_string": "c"});
        let edit = "\n\u{25cf} Update(a.rs)\n     - a\n     - b\n     + c";
        assert_eq!(call("Edit", &input), edit);
        assert_eq!(result("one\ntwo\n"), "  \u{23bf}  one\n     two");
        assert_eq!(result(""), "  \u{23bf}  (No content)");
        let shell = call("Bash", &json!({"command": "ls"}));
        assert_eq!(shell, "\n\u{25cf} Bash(ls)");
    }
}
