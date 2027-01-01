use std::collections::HashMap;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

use jiff::Timestamp;
use serde::Serialize;
use serde_json::Value;

use crate::Kind;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    Working,
    Ended,
    #[default]
    Unknown,
}

/// A session of another agent, as its files tell it. Its text is other people's text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Talk {
    pub id: String,
    pub agent: String,
    pub project: String,
    /// The first thing the user asked, shortened.
    pub task: String,
    pub state: State,
    pub last: Option<Timestamp>,
    pub model: String,
    pub tokens: Option<u64>,
    /// The file is of a kind that Crafter does not know.
    pub odd: bool,
}

struct Seen {
    read: u64,
    talk: Talk,
}

/// Reads only what was added since the last look.
#[derive(Default)]
pub struct Tracker {
    seen: HashMap<PathBuf, Seen>,
}

const DEEPEST: usize = 4;
/// Older sessions are not worth a look.
const DAYS: u64 = 14;
const MOST: usize = 60;
/// A session that wrote so shortly ago may still be open elsewhere.
const QUIET: Duration = Duration::from_secs(120);
const LONGEST_LINE: u64 = 4 << 20;

fn files(folder: &Path, depth: usize, found: &mut Vec<(std::time::SystemTime, PathBuf)>) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            if depth < DEEPEST {
                files(&path, depth + 1, found);
            }
        } else if path.extension().is_some_and(|kind| kind == "jsonl")
            && let Ok(at) = entry.metadata().and_then(|about| about.modified())
        {
            found.push((at, path));
        }
    }
}

fn short(text: &str) -> String {
    let line = text.trim().lines().next().unwrap_or_default();
    line.chars().take(80).collect()
}

/// One line of a session file of Codex, format of December 2026.
fn codex(talk: &mut Talk, line: &Value) -> bool {
    let body = &line["payload"];
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    match (
        line["type"].as_str().unwrap_or_default(),
        body["type"].as_str().unwrap_or_default(),
    ) {
        ("session_meta", _) => {
            talk.id = text(&body["id"]);
            talk.project = text(&body["cwd"]);
            return !talk.id.is_empty();
        }
        ("turn_context", _) => {
            if let Some(model) = body["model"].as_str() {
                talk.model = model.into();
            }
        }
        ("event_msg", "user_message") if talk.task.is_empty() => {
            talk.task = short(body["message"].as_str().unwrap_or_default());
        }
        ("event_msg", "task_started") => talk.state = State::Working,
        ("event_msg", "task_complete" | "turn_aborted") => talk.state = State::Ended,
        ("event_msg", "token_count") => {
            let total = &body["info"]["total_token_usage"]["total_tokens"];
            talk.tokens = total.as_u64().or(talk.tokens);
        }
        _ => {}
    }
    true
}

impl Tracker {
    /// The newest sessions of an agent below its folder.
    pub fn look(&mut self, kind: &Kind, folder: &Path) -> Vec<Talk> {
        let mut found = Vec::new();
        files(folder, 0, &mut found);
        found.sort_unstable_by(|a, b| b.cmp(a));
        let mut talks = Vec::new();
        for (at, path) in found.into_iter().take(MOST) {
            let age = at.elapsed().unwrap_or_default();
            if age > Duration::from_secs(DAYS * 24 * 60 * 60) {
                break;
            }
            let seen = self.seen.entry(path.clone()).or_insert_with(|| Seen {
                read: 0,
                talk: Talk::default(),
            });
            // A file that is locked now is read the next time.
            let _ = read_on(kind, &path, seen);
            let mut talk = seen.talk.clone();
            talk.agent = kind.id.into();
            talk.last = Timestamp::try_from(at).ok();
            if talk.id.is_empty() {
                // Copilot names the folder of a session after it.
                let name = path.parent().and_then(Path::file_name);
                talk.id = name.unwrap_or_default().to_string_lossy().into_owned();
            }
            if talk.state == State::Working && age > QUIET {
                talk.state = State::Unknown;
            }
            talks.push(talk);
        }
        talks
    }

    pub fn forget(&mut self) {
        self.seen.clear();
    }
}

impl Talk {
    /// Two programs must never write to one session.
    pub fn may_go_on(&self, now: Timestamp) -> bool {
        let quiet = self
            .last
            .is_some_and(|last| now.duration_since(last).unsigned_abs() > QUIET);
        !self.odd && !self.id.is_empty() && self.state != State::Working && quiet
    }
}

fn read_on(kind: &Kind, path: &Path, seen: &mut Seen) -> std::io::Result<()> {
    let mut file = std::fs::File::open(path)?;
    let length = file.metadata()?.len();
    if length < seen.read {
        // Written anew.
        (seen.read, seen.talk) = (0, Talk::default());
    }
    if length == seen.read || seen.talk.odd {
        return Ok(());
    }
    let is_first = seen.read == 0;
    file.seek(SeekFrom::Start(seen.read))?;
    let mut lines = BufReader::new(file);
    let mut line = Vec::new();
    let mut n = 0;
    loop {
        line.clear();
        let size = std::io::Read::take(&mut lines, LONGEST_LINE).read_until(b'\n', &mut line)?;
        // The rest of a line that is being written comes the next time.
        if size == 0 || line.last() != Some(&b'\n') && (size as u64) < LONGEST_LINE {
            return Ok(());
        }
        seen.read += size as u64;
        let known = match serde_json::from_slice::<Value>(&line) {
            Ok(value) if kind.id == "codex" => codex(&mut seen.talk, &value),
            Ok(_) => true,
            Err(_) => !is_first || n > 0,
        };
        if is_first && n == 0 && (!known || kind.id == "codex" && seen.talk.id.is_empty()) {
            seen.talk.odd = true;
            return Ok(());
        }
        n += 1;
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    const SESSION: &str = r#"{"timestamp":"x","type":"session_meta","payload":{"id":"s1","cwd":"D:\\Work\\app","base_instructions":{"text":"long"}}}
{"timestamp":"x","type":"event_msg","payload":{"type":"task_started","turn_id":"1"}}
{"timestamp":"x","type":"turn_context","payload":{"cwd":"D:\\Work\\app","model":"some-model"}}
{"timestamp":"x","type":"something_new","payload":[1,2]}
{"timestamp":"x","type":"event_msg","payload":{"type":"user_message","message":"Fix the login\nplease"}}
"#;

    #[test]
    fn a_codex_session_is_followed_while_it_grows() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("2026/12/25");
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("rollout-1.jsonl");
        std::fs::write(&path, SESSION).unwrap();
        let odd = "{\"version\": 9}\n";
        std::fs::write(folder.join("rollout-2.jsonl"), odd).unwrap();
        let codex = Kind::of("codex").unwrap();
        let mut tracker = Tracker::default();
        let now = Timestamp::now();
        let mut look = || {
            let mut talks = tracker.look(codex, dir.path());
            talks.sort_by_key(|talk| talk.odd);
            talks
        };
        let talks = look();
        let one = &talks[0];
        assert_eq!(
            (one.id.as_str(), one.task.as_str()),
            ("s1", "Fix the login")
        );
        assert_eq!((one.model.as_str(), one.tokens), ("some-model", None));
        assert_eq!(
            (one.state, one.project.as_str()),
            (State::Working, "D:\\Work\\app")
        );
        assert!(!one.may_go_on(now));
        assert!(talks[1].odd && talks[1].tokens.is_none());

        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        let more = r#"{"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"total_tokens":1234}}}}"#;
        write!(
            file,
            "{more}\n{{\"type\":\"event_msg\",\"payload\":{{\"type\":\"task_co"
        )
        .unwrap();
        assert_eq!(
            (look()[0].tokens, look()[0].state),
            (Some(1234), State::Working)
        );
        writeln!(file, "mplete\"}}}}").unwrap();
        let ended = look().remove(0);
        assert_eq!(ended.state, State::Ended);
        // It was written a moment ago, so it may still be open somewhere.
        assert!(!ended.may_go_on(now));
        assert!(ended.may_go_on(now + jiff::SignedDuration::from_mins(5)));
    }
}
