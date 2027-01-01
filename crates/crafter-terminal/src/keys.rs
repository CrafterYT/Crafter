//! What a terminal sends for a key, as xterm does it.

use alacritty_terminal::term::TermMode;
use crafter_core::terminal::{Cell, Key, Modifiers};

fn code(held: Modifiers) -> u8 {
    1 + u8::from(held.shift) + 2 * u8::from(held.alt) + 4 * u8::from(held.control)
}

pub fn key(key: Key, held: Modifiers, mode: TermMode) -> Vec<u8> {
    let code = code(held);
    // `ESC [ A`, or `ESC O A` for programs that ask for it, or `ESC [ 1 ; 5 A` with modifiers.
    let letter = |letter: char, application: bool| match (code, application) {
        (1, true) => format!("\x1bO{letter}"),
        (1, false) => format!("\x1b[{letter}"),
        _ => format!("\x1b[1;{code}{letter}"),
    };
    let number = |number: u8| match code {
        1 => format!("\x1b[{number}~"),
        _ => format!("\x1b[{number};{code}~"),
    };
    let alt = if held.alt { "\x1b" } else { "" };
    let cursor = mode.contains(TermMode::APP_CURSOR);
    match key {
        Key::Enter => format!("{alt}\r"),
        Key::Tab if held.shift => "\x1b[Z".into(),
        Key::Tab => format!("{alt}\t"),
        Key::Backspace if held.control => "\x08".into(),
        Key::Backspace => format!("{alt}\x7f"),
        Key::Escape => format!("{alt}\x1b"),
        Key::Up => letter('A', cursor),
        Key::Down => letter('B', cursor),
        Key::Right => letter('C', cursor),
        Key::Left => letter('D', cursor),
        Key::Home => letter('H', cursor),
        Key::End => letter('F', cursor),
        Key::Insert => number(2),
        Key::Delete => number(3),
        Key::PageUp => number(5),
        Key::PageDown => number(6),
        Key::Function(n @ 1..=4) => letter(char::from(b'O' + n), true),
        Key::Function(5) => number(15),
        Key::Function(n @ 6..=10) => number(n + 11),
        Key::Function(n @ 11..=12) => number(n + 12),
        Key::Function(_) => String::new(),
    }
    .into_bytes()
}

pub fn text(text: &str, held: Modifiers) -> Vec<u8> {
    let mut letters = text.chars();
    if let (Some(letter), None) = (letters.next(), letters.next()) {
        // AltGr arrives as Ctrl+Alt, together with the character it makes.
        let made_by_altgr = held.control && held.alt && !letter.is_ascii_alphabetic();
        if held.control && !made_by_altgr {
            let sent = match letter.to_ascii_lowercase() {
                letter @ 'a'..='z' => Some(letter as u8 & 0x1f),
                ' ' | '@' | '2' => Some(0),
                '[' => Some(0x1b),
                '\\' => Some(0x1c),
                ']' => Some(0x1d),
                '^' | '6' => Some(0x1e),
                '_' | '-' | '/' => Some(0x1f),
                // It is a control character already.
                letter if letter.is_ascii_control() => Some(letter as u8),
                _ => None,
            };
            if let Some(byte) = sent {
                return if held.alt {
                    vec![0x1b, byte]
                } else {
                    vec![byte]
                };
            }
        } else if held.alt && !made_by_altgr {
            return format!("\x1b{text}").into_bytes();
        }
    }
    text.as_bytes().to_vec()
}

/// Pasted text cannot press keys: only tabs and line ends stay of the control characters.
pub fn paste(text: &str, mode: TermMode) -> Vec<u8> {
    let text = text.replace("\r\n", "\r").replace('\n', "\r");
    let clean: String = text
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\t' | '\r'))
        .collect();
    if mode.contains(TermMode::BRACKETED_PASTE) {
        format!("\x1b[200~{clean}\x1b[201~").into_bytes()
    } else {
        clean.into_bytes()
    }
}

/// The wheel as the program wants it, or `None` when it scrolls the history.
pub fn wheel(lines: i32, at: Cell, mode: TermMode) -> Option<Vec<u8>> {
    let times = lines.unsigned_abs() as usize;
    if mode.intersects(TermMode::MOUSE_MODE) && mode.contains(TermMode::SGR_MOUSE) {
        let button = if lines > 0 { 64 } else { 65 };
        let one = format!("\x1b[<{button};{};{}M", at.col + 1, at.row + 1);
        Some(one.repeat(times).into_bytes())
    } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
        let arrow = if lines > 0 { Key::Up } else { Key::Down };
        Some(key(arrow, Modifiers::default(), mode).repeat(times))
    } else {
        None
    }
}
