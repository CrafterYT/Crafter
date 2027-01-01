//! What happens at once, without a model (build spec, section 7.3). The window itself
//! handles what is only about the window, and stopping.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Instant {
    Status,
    Play(String),
    Remind(String),
    Note(String),
    Open(String),
    Brief,
    Hive(String),
    Hand(String),
    /// The app of another assistant, and what to write there.
    Ask(String, String),
    /// Another company's agent, and its task.
    Agent(String, String),
    /// `None` turns it to the other state.
    Private(Option<bool>),
    Pause,
    Help,
}

/// A typed `/command`. An error is a line for the user.
pub fn parse(text: &str) -> Result<Instant, String> {
    let (name, rest) = text
        .trim()
        .split_once(char::is_whitespace)
        .unwrap_or((text.trim(), ""));
    let rest = rest.trim().to_owned();
    let needs = |what: &str, make: fn(String) -> Instant| match rest.as_str() {
        "" => Err(format!("Write {what} after {name}.")),
        _ => Ok(make(rest.clone())),
    };
    match name.to_lowercase().as_str() {
        "/status" => Ok(Instant::Status),
        "/play" => Ok(Instant::Play(rest)),
        "/remind" => needs(
            "when and what, such as \"at 17:00 call home\",",
            Instant::Remind,
        ),
        "/note" | "/inbox" => needs("your note", Instant::Note),
        "/open" => needs("the name of a note or folder", Instant::Open),
        "/brief" => Ok(Instant::Brief),
        "/hive" => needs("the task", Instant::Hive),
        "/agent" => match rest.split_once(char::is_whitespace) {
            Some((id, task)) => Ok(Instant::Agent(id.to_lowercase(), task.trim().into())),
            None => Err("Write the agent and the task, such as /agent codex fix the tests.".into()),
        },
        "/ask" => match rest.split_once(char::is_whitespace) {
            Some((who, prompt)) => Ok(Instant::Ask(who.into(), prompt.trim().into())),
            None if rest.is_empty() => {
                Err("Write whom and what, such as /ask chatgpt draw a cat.".into())
            }
            None => Ok(Instant::Ask(rest, String::new())),
        },
        "/hand" => needs("the task", Instant::Hand),
        "/private" => match rest.as_str() {
            "" => Ok(Instant::Private(None)),
            "on" => Ok(Instant::Private(Some(true))),
            "off" => Ok(Instant::Private(Some(false))),
            _ => Err("Write /private on or /private off.".into()),
        },
        "/pause" => Ok(Instant::Pause),
        "/help" => Ok(Instant::Help),
        _ => Err(format!(
            "There is no command {name}. Type / to see all of them."
        )),
    }
}

/// A few sentences that mean a command. Only the whole sentence counts.
pub fn phrase(text: &str) -> Option<Instant> {
    let text = text.trim().trim_end_matches(['?', '.', '!']).to_lowercase();
    match text.replace('\u{2019}', "'").as_str() {
        "what's running" | "what is running" | "status" => Some(Instant::Status),
        "show my brief" | "show today's brief" => Some(Instant::Brief),
        _ => None,
    }
}

/// `Spotify` of "open Spotify, please". Longer sentences are not about one app.
pub fn app_to_open(text: &str) -> Option<&str> {
    let text = text.trim().trim_end_matches(['?', '.', '!']);
    let (verb, name) = text.split_once(' ')?;
    if !["open", "launch", "start"]
        .iter()
        .any(|one| verb.eq_ignore_ascii_case(one))
    {
        return None;
    }
    let name = name.trim().trim_end_matches("please").trim_end();
    let name = name.trim_end_matches(',').trim_end_matches(" app");
    let name = name.trim_start_matches("the ").trim();
    (!name.is_empty() && name.split(' ').count() <= 4 && !name.contains([',', '/', '\\']))
        .then_some(name)
}

/// `chatgpt` and `draw a cat` of "ask chatgpt to draw a cat".
pub fn asked(text: &str) -> Option<(&str, &str)> {
    let (verb, rest) = text.trim().split_once(char::is_whitespace)?;
    let (who, prompt) = rest.trim().split_once(char::is_whitespace)?;
    let prompt = prompt.trim();
    let prompt = prompt.strip_prefix("to ").unwrap_or(prompt).trim();
    (verb.eq_ignore_ascii_case("ask") && !prompt.is_empty()).then_some((who, prompt))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_and_phrases() {
        assert_eq!(
            parse("/note  buy milk "),
            Ok(Instant::Note("buy milk".into()))
        );
        assert_eq!(parse("/Private off"), Ok(Instant::Private(Some(false))));
        assert!(parse("/hive").is_err());
        assert!(parse("/fly").unwrap_err().contains("/fly"));
        assert_eq!(phrase("What\u{2019}s running?"), Some(Instant::Status));
        assert_eq!(phrase("what's running in my head"), None);
        assert_eq!(app_to_open("open spotify"), Some("spotify"));
        assert_eq!(
            app_to_open("Launch the Notepad app, please."),
            Some("Notepad")
        );
        assert_eq!(app_to_open("open spotify and play my newest list"), None);
        assert_eq!(app_to_open("reopen spotify"), None);
        let cat = ("chatgpt".to_owned(), "draw a\ncat".to_owned());
        assert_eq!(
            parse("/ask chatgpt draw a\ncat"),
            Ok(Instant::Ask(cat.0, cat.1))
        );
        assert_eq!(
            parse("/ask claude"),
            Ok(Instant::Ask("claude".into(), String::new()))
        );
        assert!(parse("/ask").is_err());
        assert_eq!(
            asked("Ask ChatGPT to draw a cat"),
            Some(("ChatGPT", "draw a cat"))
        );
        assert_eq!(asked("ask chatgpt"), None);
    }
}
