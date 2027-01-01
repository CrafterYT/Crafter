//! The Terminal view: the output of the sessions and the shells of the user.

use std::cell::{Cell as Value, RefCell};
use std::collections::{BTreeSet, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crafter_core::clock::{Clock, SystemClock};
use crafter_core::event::{Event, Fields, MessageKind, OutputLine};
use crafter_core::facade::Command;
use crafter_core::ids::SessionId;
use crafter_core::preferences::Preference;
use crafter_core::terminal::{
    Cell, CursorShape, Key, Modifiers, Run, Select, ShellKind, Terminal, TerminalCommand,
};
use crafter_core::vault::{Answer, Query};
use jiff::tz::TimeZone;
use slint::platform::Key as Pressed;
use slint::{Color, ComponentHandle, Global, Model, SharedString, Timer, TimerMode, VecModel};

use crate::cards;
use crate::shell::{Pending, Shell};
use crate::slint_ui::{Segment, Term, TermCursor, TermRow, TermRun, TermTab, Tone};
use crate::store::text;
use crate::view::model;

/// The core keeps as many.
const MAX_LINES: usize = 20_000;
/// So the oldest lines do not leave one by one.
const SLACK: usize = 1_000;
/// Characters of one line on the screen. Copy and Save have all of them.
const LONGEST: usize = 2_000;
/// At most 60 pictures a second.
const FRAME: Duration = Duration::from_millis(16);

#[derive(Debug, Clone)]
pub(crate) struct Printed {
    session: SessionId,
    agent: String,
    line: OutputLine,
}

#[derive(Default)]
pub(crate) struct TerminalPage {
    lines: RefCell<VecDeque<Printed>>,
    output: Rc<VecModel<SharedString>>,
    agents: RefCell<BTreeSet<String>>,
    /// Whether the core sends the output now.
    watched: Value<bool>,
    tabs: RefCell<Vec<Fields>>,
    /// The shell that is drawn now.
    shown: RefCell<Option<(String, Arc<dyn Terminal>)>>,
    rows: Rc<VecModel<TermRow>>,
    drawn: RefCell<Vec<Vec<Run>>>,
    timer: Timer,
    last_frame: Value<Option<Instant>>,
    size: Value<Option<(usize, usize)>>,
    /// Parts of a line that a touchpad has scrolled.
    wheel: Value<f32>,
}

impl Shell {
    fn term(&self) -> Term<'_> {
        Term::get(self.window())
    }

    pub(crate) fn connect_terminal(self: &Rc<Self>, open: bool) {
        let term = self.term();
        term.set_open(open);
        term.set_output(self.terminal.output.clone().into());
        term.set_rows(self.terminal.rows.clone().into());
        on!(self, term.on_show_view, |shell, open| shell
            .view_terminal(open));
        on!(self, term.on_choose, |shell, tab| shell.choose_tab(&tab));
        on!(self, term.on_new_tab, |shell, id| {
            if let Some(kind) = ShellKind::ALL
                .into_iter()
                .find(|kind| kind.id() == id.as_str())
            {
                shell.send(Command::Terminal(TerminalCommand::Open(kind)));
            }
        });
        on!(self, term.on_close_tab, |shell, id| shell.ask_close(&id));
        on!(self, term.on_resized, |shell, cols, rows| {
            let size = (cols.max(2) as usize, rows.max(1) as usize);
            shell.terminal.size.set(Some(size));
            shell.with_tab(|tab| tab.resize(size.0, size.1));
        });
        on!(self, term.on_typed, |shell, text, control, alt, shift| {
            let held = Modifiers {
                control,
                alt,
                shift,
            };
            shell.with_tab(|tab| typed(tab, &text, held));
        });
        on!(self, term.on_pasted, |shell, text| {
            let lines = text.trim_end().lines().count();
            if lines > 1 {
                shell.ask_user(Pending::Paste(text.into(), lines));
            } else {
                shell.with_tab(|tab| tab.paste(&text));
            }
        });
        on!(self, term.on_wheel, |shell, lines, col, line| {
            let all = shell.terminal.wheel.get() + lines;
            shell.terminal.wheel.set(all.fract());
            if all.trunc() != 0.0 {
                shell.with_tab(|tab| tab.wheel(all.trunc() as i32, cell(col, line, false)));
            }
        });
        on!(self, term.on_select, |shell, clicks, col, line, right| {
            let by = match clicks {
                2 => Select::Words,
                3 => Select::Lines,
                _ => Select::Letters,
            };
            shell.with_tab(|tab| tab.select(cell(col, line, right), by));
        });
        on!(self, term.on_select_to, |shell, col, line, right| {
            shell.with_tab(|tab| tab.select_to(cell(col, line, right)));
        });
        term.on_selection({
            let weak = Rc::downgrade(self);
            move || {
                weak.upgrade()
                    .map(|shell| shell.selection())
                    .unwrap_or_default()
            }
        });
        on!(self, term.on_to_herald, |shell| {
            let selected = shell.selection();
            if selected.is_empty() {
                return shell.toast("Select some text first.", Tone::None);
            }
            shell.ui().set_draft(selected);
            shell.ui().invoke_set_target("herald".into());
            shell.view_terminal(false);
        });
        on!(self, term.on_changed_screen, |shell| shell.draw_soon());
        on!(self, term.on_filter, |shell| shell.filter_output());
        on!(self, term.on_set_json, |shell, on| shell.set_json(on));
        term.on_output_text({
            let weak = Rc::downgrade(self);
            move || {
                weak.upgrade()
                    .map(|shell| shell.output_text())
                    .unwrap_or_default()
            }
        });
        on!(self, term.on_save_output, |shell| {
            shell.pick_path(true, "Save the output in", |shell, folder| {
                let now = SystemClock.now().to_zoned_datetime(TimeZone::system());
                let now = now.strftime("%Y-%m-%d %H%M%S");
                let path = std::path::Path::new(&folder).join(format!("Crafter output {now}.txt"));
                let done = format!("Saved in {folder}.");
                let save = Command::Terminal(TerminalCommand::SaveOutput(path));
                shell.send_then(save, move |shell, answer| {
                    if answer.is_ok() {
                        shell.toast(&done, Tone::Green);
                    }
                });
            });
        });
    }

    pub(crate) fn terminal_event(self: &Rc<Self>, event: &Event) {
        match event {
            Event::OutputLines {
                session,
                agent,
                lines,
            } => self.printed(session, &agent.0, lines),
            Event::TerminalTab(tab) => self.tab_changed(tab),
            Event::StateLoad(state) => {
                if let Some(shells) = state.get("shells").and_then(|shells| shells.as_array()) {
                    self.show_shells(
                        &shells
                            .iter()
                            .filter_map(|id| id.as_str())
                            .collect::<Vec<_>>(),
                    );
                }
            }
            _ => {}
        }
    }

    fn with_tab(&self, act: impl FnOnce(&dyn Terminal)) {
        // Released first: a shell may call back.
        let tab = self
            .terminal
            .shown
            .borrow()
            .as_ref()
            .map(|shown| shown.1.clone());
        if let Some(tab) = tab {
            act(&*tab);
        }
    }

    fn selection(&self) -> SharedString {
        let mut selected = None;
        self.with_tab(|tab| selected = tab.selected());
        selected.unwrap_or_default().into()
    }

    /// Chat or Terminal, on the Chat page.
    pub(crate) fn view_terminal(self: &Rc<Self>, open: bool) {
        if self.term().get_open() != open {
            self.term().set_open(open);
            self.prefer(Preference::ChatTerminal(open));
        }
        self.go("chat");
    }

    pub(crate) fn switch_view(self: &Rc<Self>) {
        let on_chat = self.ui().get_page() == "chat";
        self.view_terminal(!(on_chat && self.term().get_open()));
    }

    /// The shell that is offered first, in a new tab.
    pub(crate) fn new_tab(self: &Rc<Self>) {
        if let Some(shell) = self.term().get_shells().row_data(0) {
            self.term().invoke_new_tab(shell.id);
        }
    }

    fn choose_tab(self: &Rc<Self>, id: &str) {
        let term = self.term();
        term.set_tab(id.into());
        self.show_terminal();
        term.set_asked(term.get_asked().wrapping_add(1));
    }

    fn ask_close(self: &Rc<Self>, id: &str) {
        let busy = self.facade.terminal(id).is_some_and(|tab| tab.busy());
        if busy {
            self.ask_user(Pending::CloseTab(id.to_owned()));
        } else {
            self.close_tab(id);
        }
    }

    pub(crate) fn close_tab(self: &Rc<Self>, id: &str) {
        self.send(Command::Terminal(TerminalCommand::Close(id.to_owned())));
    }

    pub(crate) fn paste(&self, text: &str) {
        self.with_tab(|tab| tab.paste(text));
        let term = self.term();
        term.set_asked(term.get_asked().wrapping_add(1));
    }

    /// The shell in front has the keyboard, and these keys belong to it.
    pub(crate) fn shell_takes(&self, typed: &str, control: bool, shift: bool) -> bool {
        let term = self.term();
        let there = self.ui().get_page() == "chat" && term.get_open() && !term.get_tab().is_empty();
        let ours = control && (shift || typed.eq_ignore_ascii_case("t"));
        there && term.get_typing() && !ours
    }

    /// Draws and listens only while someone can see it. After the page, the tab or the window
    /// has changed.
    pub(crate) fn show_terminal(self: &Rc<Self>) {
        let (page, term) = (&self.terminal, self.term());
        let seen = self.is_visible() && self.ui().get_page() == "chat" && term.get_open();
        let tab = term.get_tab();

        let watch = seen && tab.is_empty();
        if page.watched.replace(watch) != watch {
            // It sends everything again, and nobody needs it until then.
            page.lines.borrow_mut().clear();
            page.output.clear();
            term.set_json(false);
            self.send(Command::Terminal(TerminalCommand::Watch(watch)));
        }

        let wanted = (seen && !tab.is_empty()).then_some(tab);
        let shown = page.shown.borrow().as_ref().map(|shown| shown.0.clone());
        if wanted.as_deref() == shown.as_deref() {
            return;
        }
        let shell = wanted.and_then(|id| Some((id.to_string(), self.facade.terminal(&id)?)));
        page.shown.replace(shell);
        page.drawn.borrow_mut().clear();
        page.rows.clear();
        self.with_tab(|tab| {
            if let Some((cols, rows)) = page.size.get() {
                tab.resize(cols, rows);
            }
            let window = self.window().as_weak();
            tab.watch(Box::new(move || {
                // Fails only when the window is gone.
                let _ = window.upgrade_in_event_loop(|window| {
                    Term::get(&window).invoke_changed_screen();
                });
            }));
        });
        self.draw();
    }

    fn draw_soon(self: &Rc<Self>) {
        let page = &self.terminal;
        if page.timer.running() {
            return;
        }
        let since = page.last_frame.get().map_or(FRAME, |last| last.elapsed());
        let wait = FRAME.saturating_sub(since);
        page.timer
            .start(TimerMode::SingleShot, wait, self.later(Self::draw));
    }

    /// Changes the lines that differ from what is on the screen.
    fn draw(self: &Rc<Self>) {
        let (page, term) = (&self.terminal, self.term());
        page.last_frame.set(Some(Instant::now()));
        // Asking for the screen is what makes the shell tell about the next change.
        let mut screen = None;
        self.with_tab(|tab| screen = Some(tab.screen()));
        let Some(screen) = screen else { return };
        let mut drawn = page.drawn.borrow_mut();
        while page.rows.row_count() > screen.rows.len() {
            page.rows.remove(page.rows.row_count() - 1);
            drawn.pop();
        }
        for (index, runs) in screen.rows.iter().enumerate() {
            match drawn.get(index) {
                Some(old) if old == runs => {}
                Some(_) => page.rows.set_row_data(index, row(runs)),
                None => page.rows.push(row(runs)),
            }
        }
        *drawn = screen.rows;
        term.set_history(screen.history as i32);
        term.set_scrolled(screen.scrolled as i32);
        term.set_cursor(match screen.cursor {
            Some(cursor) => TermCursor {
                shown: true,
                col: cursor.col as i32,
                line: cursor.row as i32,
                cells: cursor.cells as i32,
                shape: match cursor.shape {
                    CursorShape::Block => "block",
                    CursorShape::Line => "line",
                    CursorShape::Underline => "underline",
                }
                .into(),
            },
            None => TermCursor::default(),
        });
    }

    /// A tab was opened, renamed, ended or closed.
    pub(crate) fn tab_changed(self: &Rc<Self>, tab: &Fields) {
        let id = text(tab, "id").to_owned();
        let mut tabs = self.terminal.tabs.borrow_mut();
        let known = tabs.iter().position(|known| text(known, "id") == id);
        let closed = text(tab, "state") == "closed";
        match known {
            Some(index) if closed => drop(tabs.remove(index)),
            Some(index) => tabs[index] = tab.clone(),
            None if closed => return,
            None => tabs.push(tab.clone()),
        }
        let rows = tabs.iter().map(|tab| TermTab {
            id: text(tab, "id").into(),
            title: text(tab, "title").into(),
            place: text(tab, "cwd").into(),
            ended: text(tab, "state") == "ended",
        });
        self.term().set_tabs(model(rows.collect::<Vec<_>>()));
        drop(tabs);
        if closed && self.term().get_tab() == id {
            self.choose_tab("");
        } else if known.is_none() {
            // The user has just asked for it, here or on the Launch page.
            self.view_terminal(true);
            self.choose_tab(&id);
        }
    }

    pub(crate) fn printed(self: &Rc<Self>, session: &SessionId, agent: &str, lines: &[OutputLine]) {
        let (page, term) = (&self.terminal, self.term());
        if !page.watched.get() {
            return;
        }
        let new = lines.iter().map(|line| Printed {
            session: session.clone(),
            agent: agent.to_owned(),
            line: line.clone(),
        });
        let mut all = page.lines.borrow_mut();
        let before = all.len();
        all.extend(new);
        if page.agents.borrow_mut().insert(agent.to_owned()) {
            let agents = page.agents.borrow();
            let every = Segment {
                label: "All agents".into(),
                ..Default::default()
            };
            let one = |agent: &String| Segment {
                id: agent.into(),
                label: agent.into(),
                ..Default::default()
            };
            let list: Vec<_> = std::iter::once(every)
                .chain(agents.iter().map(one))
                .collect();
            term.set_agents(model(list));
        }
        if all.len() > MAX_LINES + SLACK {
            let extra = all.len() - MAX_LINES;
            all.drain(..extra);
            drop(all);
            return self.filter_output();
        }
        if term.get_json() {
            return;
        }
        let wanted = self.wanted();
        let rows: Vec<_> = all
            .range(before..)
            .filter(|line| wanted(line))
            .map(printed_row)
            .collect();
        drop(all);
        self.widen(&rows);
        page.output.extend(rows);
    }

    fn wanted(&self) -> impl Fn(&Printed) -> bool + use<> {
        let agent = self.term().get_agent();
        let search = self.term().get_search().to_lowercase();
        move |line| {
            (agent.is_empty() || line.agent == agent.as_str())
                && (search.is_empty() || line.line.text.to_lowercase().contains(&search))
        }
    }

    fn widen(&self, rows: &[SharedString]) {
        let longest = rows.iter().map(|row| row.chars().count()).max();
        let longest = longest.unwrap_or_default() as i32;
        if longest > self.term().get_longest() {
            self.term().set_longest(longest);
        }
    }

    fn filter_output(self: &Rc<Self>) {
        if self.term().get_json() {
            return self.set_json(true);
        }
        let wanted = self.wanted();
        let lines = self.terminal.lines.borrow();
        let rows = lines.iter().filter(|line| wanted(line));
        let rows: Vec<_> = rows.map(printed_row).collect();
        self.widen(&rows);
        self.terminal.output.set_vec(rows);
    }

    /// The lines of the newest session as Claude Code wrote them.
    fn set_json(self: &Rc<Self>, on: bool) {
        self.term().set_json(on);
        if !on {
            return self.filter_output();
        }
        let wanted = self.wanted();
        let session = {
            let lines = self.terminal.lines.borrow();
            let has_log = |line: &&Printed| wanted(line) && !line.session.0.is_empty();
            lines
                .iter()
                .rev()
                .find(has_log)
                .map(|line| line.session.clone())
        };
        let Some(session) = session else {
            self.term().set_json(false);
            return self.toast("No session has written anything yet.", Tone::None);
        };
        self.ask(Query::RawOutput(session), |shell, answer| {
            if let Answer::Text(text) = answer
                && shell.term().get_json()
            {
                let rows = text.lines().map(shorter);
                let rows: Vec<_> = rows.collect();
                shell.widen(&rows);
                shell.terminal.output.set_vec(rows);
            }
        });
    }

    fn output_text(&self) -> SharedString {
        let wanted = self.wanted();
        let lines = self.terminal.lines.borrow();
        let lines = lines.iter().filter(|line| wanted(line));
        let all: Vec<_> = if self.term().get_json() {
            self.terminal
                .output
                .iter()
                .map(|row| row.to_string())
                .collect()
        } else {
            lines.map(|line| line.line.text.clone()).collect()
        };
        all.join("\n").into()
    }

    /// The bar with the oldest question to the user.
    pub(crate) fn show_waiting_bar(&self) {
        let store = self.store.borrow();
        let term = self.term();
        let first = store.waiting().next();
        term.set_waiting_id(first.map_or("", |message| &message.inner.id.0).into());
        if let Some(message) = first {
            term.set_waiting_text(cards::waiting_line(&store, message).into());
            term.set_waiting_approval(message.inner.kind == MessageKind::Approval);
        }
    }

    pub(crate) fn show_shells(&self, ids: &[&str]) {
        let shells = ShellKind::ALL
            .into_iter()
            .filter(|kind| ids.contains(&kind.id()));
        self.term().set_shells(model(shells.map(|kind| Segment {
            id: kind.id().into(),
            label: kind.label().into(),
            ..Default::default()
        })));
    }
}

fn cell(col: i32, line: i32, right: bool) -> Cell {
    Cell {
        col: col.max(0) as usize,
        row: line.max(0) as usize,
        right,
    }
}

fn row(runs: &[Run]) -> TermRow {
    let colour = |rgb: u32| Color::from_argb_encoded(0xff00_0000 | rgb);
    TermRow {
        runs: model(runs.iter().map(|run| TermRun {
            col: run.col as i32,
            cells: run.cells as i32,
            text: run.text.as_str().into(),
            ink: colour(run.ink),
            paper: run.paper.map_or(Color::default(), colour),
            bold: run.bold,
            italic: run.italic,
            underline: run.underline,
        })),
    }
}

fn shorter(line: &str) -> SharedString {
    line.chars().take(LONGEST).collect::<String>().into()
}

fn printed_row(line: &Printed) -> SharedString {
    shorter(&line.line.text)
}

/// Passes a key press of the window on to the shell.
fn typed(tab: &dyn Terminal, text: &str, held: Modifiers) {
    let Some(first) = text.chars().next() else {
        return;
    };
    if let Some(key) = special(first) {
        // Shift+Tab has a character of its own.
        let shift = held.shift || first == char::from(Pressed::Backtab);
        return tab.key(key, Modifiers { shift, ..held });
    }
    // Keys such as Ctrl alone, and those that no program knows.
    let is_private = ('\u{e000}'..='\u{f8ff}').contains(&first);
    if is_private || first.is_control() {
        return;
    }
    // AltGr arrives as Ctrl+Alt with the finished character.
    let alt_gr = held.control && held.alt && !first.is_ascii_alphanumeric();
    let held = if alt_gr { Modifiers::default() } else { held };
    tab.text(text, held);
}

fn special(typed: char) -> Option<Key> {
    let keys = [
        (Pressed::Return, Key::Enter),
        (Pressed::Tab, Key::Tab),
        (Pressed::Backtab, Key::Tab),
        (Pressed::Backspace, Key::Backspace),
        (Pressed::Escape, Key::Escape),
        (Pressed::UpArrow, Key::Up),
        (Pressed::DownArrow, Key::Down),
        (Pressed::LeftArrow, Key::Left),
        (Pressed::RightArrow, Key::Right),
        (Pressed::Home, Key::Home),
        (Pressed::End, Key::End),
        (Pressed::PageUp, Key::PageUp),
        (Pressed::PageDown, Key::PageDown),
        (Pressed::Insert, Key::Insert),
        (Pressed::Delete, Key::Delete),
        (Pressed::F1, Key::Function(1)),
        (Pressed::F2, Key::Function(2)),
        (Pressed::F3, Key::Function(3)),
        (Pressed::F4, Key::Function(4)),
        (Pressed::F5, Key::Function(5)),
        (Pressed::F6, Key::Function(6)),
        (Pressed::F7, Key::Function(7)),
        (Pressed::F8, Key::Function(8)),
        (Pressed::F9, Key::Function(9)),
        (Pressed::F10, Key::Function(10)),
        (Pressed::F11, Key::Function(11)),
        (Pressed::F12, Key::Function(12)),
    ];
    let mut keys = keys.into_iter();
    keys.find(|(key, _)| char::from(*key) == typed)
        .map(|(_, key)| key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_have_their_names() {
        assert_eq!(special('\n'), Some(Key::Enter));
        assert_eq!(special(char::from(Pressed::Backtab)), Some(Key::Tab));
        assert_eq!(special(char::from(Pressed::F12)), Some(Key::Function(12)));
        assert_eq!(special('a'), None);
        assert_eq!(special(char::from(Pressed::Shift)), None);
    }
}
