//! What the terminal view shows and sends (build spec, section 42.3).
//!
//! The bytes of a shell go straight between the terminal and the window. They never pass the
//! event bus, a log or an agent.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ShellKind {
    Powershell,
    Cmd,
    GitBash,
    Wsl,
    ClaudeCode,
}

impl ShellKind {
    pub const ALL: [Self; 5] = [
        Self::Powershell,
        Self::Cmd,
        Self::GitBash,
        Self::Wsl,
        Self::ClaudeCode,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Powershell => "powershell",
            Self::Cmd => "cmd",
            Self::GitBash => "git-bash",
            Self::Wsl => "wsl",
            Self::ClaudeCode => "claude-code",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Powershell => "PowerShell",
            Self::Cmd => "Command Prompt",
            Self::GitBash => "Git Bash",
            Self::Wsl => "WSL",
            Self::ClaudeCode => "Claude Code",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalCommand {
    /// Opens a tab in the project folder.
    Open(ShellKind),
    /// Closes the tab and ends what runs in it. The window asks first when that is something.
    Close(String),
    /// Whether the window shows the output of the sessions now.
    Watch(bool),
    /// Writes that output into a file.
    SaveOutput(PathBuf),
}

/// Text in one style, starting in column `col` and `cells` columns wide.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub col: usize,
    pub cells: usize,
    pub text: String,
    /// Colours are `0xRRGGBB`.
    pub ink: u32,
    pub paper: Option<u32>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorShape {
    Block,
    Line,
    Underline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    pub col: usize,
    pub row: usize,
    pub cells: usize,
    pub shape: CursorShape,
}

/// What is visible now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Screen {
    pub rows: Vec<Vec<Run>>,
    pub cursor: Option<Cursor>,
    /// How many lines it is scrolled back, and how many there are.
    pub scrolled: usize,
    pub history: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Enter,
    Tab,
    Backspace,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    Function(u8),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
}

/// A place on the visible screen. `right` tells the halves of a cell apart.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cell {
    pub col: usize,
    pub row: usize,
    pub right: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Select {
    Letters,
    Words,
    Lines,
}

/// One tab. All calls return at once.
pub trait Terminal: Send + Sync {
    fn screen(&self) -> Screen;

    /// `changed` runs once after each `screen` call, as soon as the picture is out of date. It
    /// may run on any thread, and must not call the terminal.
    fn watch(&self, changed: Box<dyn Fn() + Send + Sync>);

    fn resize(&self, cols: usize, rows: usize);

    /// Typed text, with the modifiers held down.
    fn text(&self, text: &str, held: Modifiers);
    fn key(&self, key: Key, held: Modifiers);
    fn paste(&self, text: &str);

    /// Lines up (positive) or down. Goes to the program when that asks for the wheel.
    fn wheel(&self, lines: i32, at: Cell);
    /// Jumps to the newest line.
    fn follow(&self);

    fn select(&self, from: Cell, by: Select);
    fn select_to(&self, to: Cell);
    /// Ends the selection and returns its text.
    fn selected(&self) -> Option<String>;
    fn deselect(&self);

    /// Whether something else than the shell itself is running.
    fn busy(&self) -> bool;
}
