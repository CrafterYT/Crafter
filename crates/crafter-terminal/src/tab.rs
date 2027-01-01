use std::borrow::Cow;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::{Cell as Glyph, Flags};
use alacritty_terminal::term::{Config, Osc52, Term, TermMode};
use alacritty_terminal::tty::{self, Options, Shell};
use alacritty_terminal::vte::ansi::CursorShape as Shape;
use crafter_core::terminal::{
    Cell, Cursor, CursorShape, Key, Modifiers, Run, Screen, Select, Terminal,
};
use crafter_process::{Job, Limits};

use crate::{Program, colours, keys};

/// The colour of selected text.
const SELECTED: u32 = 0x5B2333;
/// A window title is text from a program, so it is kept short.
const TITLE: usize = 80;

type Told = Box<dyn Fn(Option<String>) + Send + Sync>;

/// What the reading thread and the window share.
struct Shared {
    sender: OnceLock<EventLoopSender>,
    changed: OnceLock<Box<dyn Fn() + Send + Sync>>,
    /// Set until the window has taken the new picture, so it is told only once.
    stale: AtomicBool,
    size: FairMutex<WindowSize>,
    told: Told,
}

#[derive(Clone)]
struct Listener(Arc<Shared>);

/// A shell in a tab. Dropping it ends the shell and everything it started.
pub struct Tab {
    term: Arc<FairMutex<Term<Listener>>>,
    shared: Arc<Shared>,
    job: Job,
}

struct Size {
    cols: usize,
    rows: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

fn window(cols: usize, rows: usize) -> WindowSize {
    WindowSize {
        num_cols: cols as u16,
        num_lines: rows as u16,
        cell_width: 8,
        cell_height: 16,
    }
}

impl Shared {
    fn send(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        let bytes = bytes.into();
        if !bytes.is_empty()
            && let Some(sender) = self.sender.get()
        {
            let _ = sender.send(Msg::Input(bytes));
        }
    }

    fn out_of_date(&self) {
        if !self.stale.swap(true, Ordering::AcqRel)
            && let Some(changed) = self.changed.get()
        {
            changed();
        }
    }
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        match event {
            Event::Wakeup | Event::CursorBlinkingChange | Event::MouseCursorDirty => {
                self.0.out_of_date();
            }
            Event::PtyWrite(text) => self.0.send(text.into_bytes()),
            Event::TextAreaSizeRequest(answer) => {
                let size = *self.0.size.lock();
                self.0.send(answer(size).into_bytes());
            }
            Event::ColorRequest(index, answer) => {
                let colour = colours::by_index(index, &Default::default());
                self.0.send(answer(colours::unpack(colour)).into_bytes());
            }
            Event::Title(title) => {
                let title: String = title
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(TITLE)
                    .collect();
                (self.0.told)(Some(title));
            }
            Event::Exit => {
                (self.0.told)(None);
                self.0.out_of_date();
            }
            // A program must not read or change the clipboard, and there is no bell.
            Event::ClipboardStore(..)
            | Event::ClipboardLoad(..)
            | Event::ResetTitle
            | Event::Bell
            | Event::ChildExit(_) => {}
        }
    }
}

impl Tab {
    /// `told` gets every new title, and `None` when the shell has ended.
    pub fn open(
        program: &Program,
        cwd: &Path,
        env: &[(String, String)],
        history: usize,
        told: Told,
    ) -> io::Result<Self> {
        let (cols, rows) = (100, 30);
        let mut env: std::collections::HashMap<_, _> = env.iter().cloned().collect();
        for (name, value) in [
            ("TERM", "xterm-256color"),
            ("COLORTERM", "truecolor"),
            ("TERM_PROGRAM", "Crafter"),
            // Keeps Git Bash in the folder it was started in.
            ("CHERE_INVOKING", "1"),
        ] {
            env.entry(name.into()).or_insert_with(|| value.into());
        }
        let options = Options {
            // The terminal crate quotes the arguments, but not the program.
            shell: Some(Shell::new(
                format!("\"{}\"", program.path.display()),
                program.args.clone(),
            )),
            working_directory: Some(cwd.to_owned()),
            drain_on_exit: true,
            env,
            escape_args: true,
        };
        let shared = Arc::new(Shared {
            sender: OnceLock::new(),
            changed: OnceLock::new(),
            stale: AtomicBool::new(true),
            size: FairMutex::new(window(cols, rows)),
            told,
        });
        let config = Config {
            scrolling_history: history,
            osc52: Osc52::Disabled,
            ..Config::default()
        };
        let listener = Listener(Arc::clone(&shared));
        let term = Term::new(config, &Size { cols, rows }, listener.clone());
        let term = Arc::new(FairMutex::new(term));
        let job = Job::new(Limits::default())?;
        let pty = tty::new(&options, window(cols, rows), 0)?;
        // The shell is running already, so this comes a moment after its start. It has not
        // read a command by then.
        job.add(pty.child_watcher().raw_handle().cast())?;
        let events = EventLoop::new(Arc::clone(&term), listener, pty, true, false)?;
        let _ = shared.sender.set(events.channel());
        events.spawn();
        Ok(Self { term, shared, job })
    }

    fn mode(&self) -> TermMode {
        *self.term.lock().mode()
    }

    /// Typing jumps to the newest line, as in every terminal.
    fn send(&self, bytes: Vec<u8>) {
        self.follow();
        self.shared.send(bytes);
    }

    fn redraw(&self) {
        self.shared.out_of_date();
    }

    /// Ends the shell and everything it started.
    pub fn end(&self) {
        let _ = self.job.end();
        if let Some(sender) = self.shared.sender.get() {
            let _ = sender.send(Msg::Shutdown);
        }
    }
}

impl Drop for Tab {
    fn drop(&mut self) {
        self.end();
    }
}

fn place(term: &Term<Listener>, cell: Cell) -> (Point, Side) {
    let grid = term.grid();
    let line = cell.row.min(term.screen_lines() - 1) as i32 - grid.display_offset() as i32;
    let side = if cell.right { Side::Right } else { Side::Left };
    let column = Column(cell.col.min(term.columns() - 1));
    (Point::new(Line(line), column), side)
}

/// Letters that every monospaced font draws exactly one cell wide. They can share a run.
fn steady(letter: char) -> bool {
    letter.is_ascii() || ('\u{2500}'..='\u{259F}').contains(&letter)
}

impl Terminal for Tab {
    fn screen(&self) -> Screen {
        let term = self.term.lock();
        // Under the lock: what comes later sets it again.
        self.shared.stale.store(false, Ordering::Release);
        let content = term.renderable_content();
        let offset = content.display_offset as i32;
        let mut screen = Screen {
            rows: vec![Vec::new(); term.screen_lines()],
            cursor: None,
            scrolled: content.display_offset,
            history: term.history_size(),
        };
        for item in content.display_iter {
            let glyph: &Glyph = item.cell;
            if glyph
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            let mut ink = colours::resolve(glyph.fg, content.colors);
            let mut paper = colours::resolve(glyph.bg, content.colors);
            if glyph.flags.contains(Flags::DIM) {
                ink = colours::dim(ink);
            }
            if glyph.flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut ink, &mut paper);
            }
            if content
                .selection
                .is_some_and(|range| range.contains(item.point))
            {
                paper = SELECTED;
            }
            let plain = colours::by_index(257, &Default::default());
            let col = item.point.column.0;
            let run = Run {
                col,
                cells: if glyph.flags.contains(Flags::WIDE_CHAR) {
                    2
                } else {
                    1
                },
                text: String::new(),
                ink,
                paper: (paper != plain).then_some(paper),
                bold: glyph.flags.contains(Flags::BOLD),
                italic: glyph.flags.contains(Flags::ITALIC),
                underline: glyph.flags.intersects(Flags::ALL_UNDERLINES),
            };
            let letter = match glyph.c {
                _ if glyph.flags.contains(Flags::HIDDEN) => ' ',
                '\t' => ' ',
                letter => letter,
            };
            let Some(row) = screen.rows.get_mut((item.point.line.0 + offset) as usize) else {
                continue;
            };
            let same = |last: &Run| {
                last.col + last.cells == col
                    && (last.ink, last.paper, last.bold, last.italic, last.underline)
                        == (run.ink, run.paper, run.bold, run.italic, run.underline)
                    && steady(letter)
                    && last.text.chars().all(steady)
            };
            match row.last_mut() {
                Some(last) if same(last) => {
                    last.cells += 1;
                    last.text.push(letter);
                }
                _ => {
                    let mut run = run;
                    run.text.push(letter);
                    run.text.extend(glyph.zerowidth().into_iter().flatten());
                    row.push(run);
                }
            }
        }
        for row in &mut screen.rows {
            // Empty ends need no drawing.
            while let Some(last) = row.last_mut()
                && last.paper.is_none()
                && !last.underline
            {
                let kept = last.text.trim_end_matches(' ').len();
                last.cells -= last.text.len() - kept;
                last.text.truncate(kept);
                if kept > 0 {
                    break;
                }
                row.pop();
            }
        }
        let point = content.cursor.point;
        let shape = match content.cursor.shape {
            Shape::Hidden => None,
            Shape::Beam => Some(CursorShape::Line),
            Shape::Underline => Some(CursorShape::Underline),
            Shape::Block | Shape::HollowBlock => Some(CursorShape::Block),
        };
        let row = (point.line.0 + offset) as usize;
        screen.cursor = shape.filter(|_| row < screen.rows.len()).map(|shape| {
            let wide = term.grid()[point].flags.contains(Flags::WIDE_CHAR);
            Cursor {
                col: point.column.0,
                row,
                cells: if wide { 2 } else { 1 },
                shape,
            }
        });
        screen
    }

    fn watch(&self, changed: Box<dyn Fn() + Send + Sync>) {
        let _ = self.shared.changed.set(changed);
        self.shared.stale.store(false, Ordering::Release);
        self.redraw();
    }

    fn resize(&self, cols: usize, rows: usize) {
        let (cols, rows) = (cols.clamp(2, 1000), rows.clamp(1, 500));
        let mut term = self.term.lock();
        if (term.columns(), term.screen_lines()) == (cols, rows) {
            return;
        }
        term.resize(Size { cols, rows });
        drop(term);
        *self.shared.size.lock() = window(cols, rows);
        if let Some(sender) = self.shared.sender.get() {
            let _ = sender.send(Msg::Resize(window(cols, rows)));
        }
        self.redraw();
    }

    fn text(&self, text: &str, held: Modifiers) {
        self.send(keys::text(text, held));
    }

    fn key(&self, key: Key, held: Modifiers) {
        self.send(keys::key(key, held, self.mode()));
    }

    fn paste(&self, text: &str) {
        self.send(keys::paste(text, self.mode()));
    }

    fn wheel(&self, lines: i32, at: Cell) {
        match keys::wheel(lines, at, self.mode()) {
            Some(bytes) => self.shared.send(bytes),
            None => {
                self.term.lock().scroll_display(Scroll::Delta(lines));
                self.redraw();
            }
        }
    }

    fn follow(&self) {
        let mut term = self.term.lock();
        if term.grid().display_offset() > 0 {
            term.scroll_display(Scroll::Bottom);
            drop(term);
            self.redraw();
        }
    }

    fn select(&self, from: Cell, by: Select) {
        let by = match by {
            Select::Letters => SelectionType::Simple,
            Select::Words => SelectionType::Semantic,
            Select::Lines => SelectionType::Lines,
        };
        let mut term = self.term.lock();
        let (point, side) = place(&term, from);
        term.selection = Some(Selection::new(by, point, side));
        drop(term);
        self.redraw();
    }

    fn select_to(&self, to: Cell) {
        let mut term = self.term.lock();
        let (point, side) = place(&term, to);
        if let Some(selection) = &mut term.selection {
            selection.update(point, side);
        }
        drop(term);
        self.redraw();
    }

    fn selected(&self) -> Option<String> {
        let text = self.term.lock().selection_to_string()?;
        self.deselect();
        (!text.is_empty()).then_some(text)
    }

    fn deselect(&self) {
        if self.term.lock().selection.take().is_some() {
            self.redraw();
        }
    }

    fn busy(&self) -> bool {
        self.job.usage().is_ok_and(|usage| usage.processes > 1)
    }
}
