//! Puts a prompt into the app of another assistant. The user presses Enter there and works with
//! the answer; Crafter does not read it.

use std::time::{Duration, Instant};

use crafter_core::{CrafterError, Result};

use crate::apps::{App, open};
use crate::controls::message_box;
use crate::input::{keys, lines};
use crate::windows_list::{focus, windows};

#[derive(Debug, PartialEq, Eq)]
pub struct Assistant {
    pub name: &'static str,
    /// How the user calls it.
    words: &'static [&'static str],
    /// Its apps, the best one first. Their programs have the same names.
    apps: &'static [&'static str],
    /// Its own link that opens a new chat with a prompt, up to this length.
    link: Option<(&'static str, usize)>,
}

const ALL: [Assistant; 2] = [
    Assistant {
        name: "ChatGPT",
        words: &["chatgpt", "gpt"],
        // Its links are only for signing in.
        apps: &["ChatGPT Classic", "ChatGPT"],
        link: None,
    },
    Assistant {
        name: "Claude",
        words: &["claude"],
        apps: &["Claude"],
        link: Some(("claude://claude.ai/new?q=", 14_000)),
    },
];

/// An app that was closed takes long on a slow PC.
const START: Duration = Duration::from_secs(60);
const PAUSE: Duration = Duration::from_millis(300);
const ARRIVAL: Duration = Duration::from_secs(5);

pub fn assistant(word: &str) -> Option<&'static Assistant> {
    let word = word.to_lowercase();
    ALL.iter().find(|one| one.words.contains(&word.as_str()))
}

impl Assistant {
    /// Opens the app with `prompt` in its message box, and sends it only if `send` says so.
    pub fn ask(&self, apps: &[App], prompt: &str, send: bool) -> Result<()> {
        let mut own = self.apps.iter();
        let app = own.find_map(|name| apps.iter().find(|app| app.name == *name));
        let app = app.ok_or_else(|| {
            CrafterError::app(format!("The {} app is not on this PC.", self.name))
        })?;
        if prompt.is_empty() {
            return open(app);
        }
        match self.link {
            Some((link, most)) => {
                let link = format!("{link}{}", encode(prompt));
                if link.len() > most {
                    let text = format!("This is too long for {}. Paste it there.", self.name);
                    return Err(CrafterError::app(text));
                }
                open(&App {
                    name: app.name.clone(),
                    path: link.into(),
                })?;
            }
            None => {
                open(app)?;
                self.write(&app.name, prompt)?;
            }
        }
        if !send {
            return Ok(());
        }
        // Only what is there as the user wrote it is sent.
        let window = self.wait(|| {
            let found = written(&app.name)?;
            Ok(found.and_then(|(id, text)| holds(&text, prompt).then_some(id)))
        })?;
        keys(window, "Enter")
    }

    /// While the page loads, what is typed may be lost. It is typed again only if nothing of it
    /// arrived, because apps turn some signs into formats.
    fn write(&self, app: &str, prompt: &str) -> Result<()> {
        for _ in 0..3 {
            let (id, before) = self.wait(|| ready(app))?;
            lines(id, prompt)?;
            // The app shows it a moment later.
            let start = Instant::now();
            while start.elapsed() < ARRIVAL {
                std::thread::sleep(PAUSE);
                let (_, after) = self.wait(|| written(app))?;
                if after.trim() != before.trim() {
                    return Ok(());
                }
            }
        }
        Err(self.not_found())
    }

    fn not_found(&self) -> CrafterError {
        CrafterError::app(format!(
            "{} is open, but your prompt was not found in it. Is it signed in?",
            self.name
        ))
    }

    /// Looks until the app is ready.
    fn wait<T>(&self, mut look: impl FnMut() -> Result<Option<T>>) -> Result<T> {
        let start = Instant::now();
        loop {
            match look() {
                Ok(Some(found)) => return Ok(found),
                Err(error) if start.elapsed() > START => return Err(error),
                Ok(None) if start.elapsed() > START => return Err(self.not_found()),
                _ => std::thread::sleep(PAUSE),
            }
        }
    }
}

fn window_of(app: &str) -> Option<isize> {
    let all = windows().into_iter();
    let mut own = all.filter(|window| window.app.eq_ignore_ascii_case(app));
    own.next().map(|window| window.id)
}

/// The window of the app, and what is in its message box.
fn written(app: &str) -> Result<Option<(isize, String)>> {
    let Some(id) = window_of(app) else {
        return Ok(None);
    };
    message_box(id, |_, text| Ok((id, text)))
}

/// The same, with the box ready for typing.
fn ready(app: &str) -> Result<Option<(isize, String)>> {
    let Some(id) = window_of(app) else {
        return Ok(None);
    };
    message_box(id, |field, text| {
        focus(id)?;
        // SAFETY: the field lives as long as this call.
        #[allow(unsafe_code)]
        unsafe { field.SetFocus() }.map_err(crate::failed("Nothing can be typed there."))?;
        Ok((id, text))
    })
}

/// Whether a field has this prompt in it. Apps change spaces, line breaks and signs like `*`.
fn holds(field: &str, prompt: &str) -> bool {
    let plain = |text: &str| -> String { text.chars().filter(|c| c.is_alphanumeric()).collect() };
    plain(field).contains(&plain(prompt))
}

/// For the end of a link.
fn encode(text: &str) -> String {
    let mut done = String::new();
    for byte in text.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                done.push(char::from(byte));
            }
            _ => done.push_str(&format!("%{byte:02X}")),
        }
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompts_fit_into_links_and_are_found_again() {
        assert_eq!(assistant("GPT").map(|one| one.name), Some("ChatGPT"));
        assert_eq!(assistant("gemini"), None);
        assert_eq!(encode("a b&c=\u{e9}\n"), "a%20b%26c%3D%C3%A9%0A");
        assert!(holds("Draw a cat\r\n\r\nin red ", "Draw a cat\nin red"));
        assert!(holds("Draw:\n\u{2022} one cat", "Draw:\n* `one` **cat**"));
        assert!(!holds("", "Draw a cat"));
        assert!(!holds("Draw", "Draw a cat"));
        let error = ALL[0].ask(&[], "Hello", false).unwrap_err();
        assert!(error.to_string().contains("not on this PC"));
    }

    #[test]
    #[ignore = "writes into the real app, and sends nothing"]
    fn a_prompt_reaches_the_app() {
        let who = std::env::var("CRAFTER_ASK").unwrap();
        let start = Instant::now();
        let done = assistant(&who).unwrap().ask(
            &crate::apps(&Default::default()),
            "This is a test of Crafter.\n* `one` & **two**\n1. \u{e9}xtra signs: 100%?",
            false,
        );
        println!("{done:?} after {:?}", start.elapsed());
        done.unwrap();
    }
}
