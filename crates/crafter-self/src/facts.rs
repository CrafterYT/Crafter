//! Facts about the user: one line each, with where it came from (build spec, section 16.2).

use crafter_core::{CrafterError, Result};
use crafter_memory::{Memory, Note, Saved};

/// The notes in `01-Memory/Self`, and what the user calls them.
pub const SECTIONS: [(&str, &str); 4] = [
    ("profile", "Profile"),
    ("style", "Style"),
    ("routines", "Routines"),
    ("setup", "Setup"),
];
const LONGEST: usize = 400;
const ADDED: &str = "added by you in Crafter";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fact {
    pub section: String,
    pub text: String,
    /// A path in the vault, or words.
    pub source: String,
}

/// Where a fact came from.
pub enum Source<'a> {
    User,
    Note(&'a str),
}

fn path(memory: &Memory, section: &str) -> Result<String> {
    if !SECTIONS.iter().any(|(name, _)| *name == section) {
        return Err(CrafterError::app(format!("There is no section {section}.")));
    }
    Ok(memory.path(&format!("01-Memory/Self/{section}.md")))
}

fn read_line(section: &str, line: &str) -> Option<Fact> {
    let line = line.trim_end().strip_prefix("- ")?;
    // The source is in the last brackets.
    let (text, source) = match line
        .strip_suffix(')')
        .and_then(|line| line.rsplit_once(" ("))
    {
        Some((text, source)) => (text, source),
        None => (line, ""),
    };
    let source = source.trim_start_matches("[[").trim_end_matches("]]");
    Some(Fact {
        section: section.into(),
        text: text.trim().into(),
        source: source.into(),
    })
}

/// All of them, also those the user wrote into the notes.
pub fn facts(memory: &Memory) -> Vec<Fact> {
    let read = |(section, _): (&'static str, _)| {
        let note = memory.read(&path(memory, section).ok()?).ok()?;
        let facts = note
            .body
            .lines()
            .filter_map(|line| read_line(section, line));
        Some(facts.collect::<Vec<_>>())
    };
    SECTIONS.into_iter().filter_map(read).flatten().collect()
}

pub fn add(memory: &Memory, section: &str, text: &str, source: &Source<'_>) -> Result<()> {
    let path = path(memory, section)?;
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() || text.chars().count() > LONGEST {
        let why = format!("A fact has 1 to {LONGEST} letters.");
        return Err(CrafterError::app(why));
    }
    let known = facts(memory);
    if known
        .iter()
        .any(|fact| fact.text.eq_ignore_ascii_case(&text))
    {
        return Ok(());
    }
    let source = match source {
        Source::User => ADDED.to_owned(),
        Source::Note(path) => format!("[[{}]]", path.trim_end_matches(".md")),
    };
    let title = SECTIONS.iter().find(|(name, _)| *name == section);
    let title = title.map_or(section, |(_, title)| title);
    let new = || {
        Note::new("self", title, "What you told Crafter about yourself.")
            .with_body(format!("# {title}\n\n"))
    };
    memory.append(&path, new, &format!("- {text} ({source})\n"))
}

pub fn forget(memory: &Memory, section: &str, text: &str) -> Result<()> {
    let path = path(memory, section)?;
    let mut note = memory.read(&path)?;
    let is_it = |line: &str| read_line(section, line).is_some_and(|fact| fact.text == text);
    let kept = note.body.split_inclusive('\n').filter(|line| !is_it(line));
    note.body = kept.collect();
    match memory.save(&path, &note)? {
        Saved::Proposed(path) => Err(CrafterError::app(format!(
            "You changed this note yourself, so Crafter did not touch it. Its version is {path}."
        ))),
        _ => Ok(()),
    }
}

/// The part of the prompt that says who the user is, with the most useful first.
pub fn persona(facts: &[Fact], role: &str, longest: usize) -> String {
    let order = match role {
        "herald" | "steward" => ["profile", "style", "routines", "setup"],
        _ => ["style", "setup", "profile", "routines"],
    };
    let sections: Vec<_> = order
        .iter()
        .map(|section| {
            let own = facts.iter().filter(|fact| fact.section == *section);
            own.map(|fact| format!("- {}\n", fact.text))
                .collect::<Vec<_>>()
        })
        .filter(|lines| !lines.is_empty())
        .collect();
    let each = longest / sections.len().max(1);
    sections.iter().map(|lines| shorten(lines, each)).collect()
}

/// Keeps the first and the last lines: the oldest are the basics, the newest the news.
fn shorten(lines: &[String], longest: usize) -> String {
    let (mut head, mut tail) = (Vec::new(), Vec::new());
    let mut left = longest;
    let (mut from, mut to) = (0, lines.len());
    while from < to {
        let line = if head.len() <= tail.len() {
            &lines[from]
        } else {
            &lines[to - 1]
        };
        if line.len() > left {
            break;
        }
        left -= line.len();
        if head.len() <= tail.len() {
            head.push(line.as_str());
            from += 1;
        } else {
            tail.push(line.as_str());
            to -= 1;
        }
    }
    tail.reverse();
    head.concat() + &tail.concat()
}

/// The standing rules that the user accepted.
pub fn rules(memory: &Memory) -> String {
    let folder = memory.path("00-System/Rules/standing");
    let rules = crate::inbox::notes(memory, &folder);
    let active = rules
        .iter()
        .filter(|(_, note)| note.text("status") == "active");
    active
        .map(|(_, note)| format!("- {}\n", note.text("summary")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fact(section: &str, text: &str) -> Fact {
        Fact {
            section: section.into(),
            text: text.into(),
            source: String::new(),
        }
    }

    #[test]
    fn a_persona_fits_and_keeps_the_first_and_the_last() {
        let mut facts: Vec<_> = (0..100)
            .map(|n| fact("profile", &format!("fact {n:02}")))
            .collect();
        facts.push(fact("setup", "Uses Visual Studio"));
        let text = persona(&facts, "herald", 200);
        assert!(text.len() <= 200, "{}", text.len());
        for part in ["fact 00", "fact 99", "Visual Studio"] {
            assert!(text.contains(part), "{part}");
        }
        assert!(!text.contains("fact 50"));
        assert!(persona(&facts, "builder", 200).starts_with("- Uses Visual"));
        assert_eq!(persona(&[], "herald", 200), "");
    }

    #[test]
    fn a_line_with_brackets_keeps_its_source() {
        let read = read_line("style", "- Likes C (not C++) ([[Hive/x]])").unwrap();
        assert_eq!(
            (read.text.as_str(), read.source.as_str()),
            ("Likes C (not C++)", "Hive/x")
        );
        assert_eq!(read_line("style", "- Mine").unwrap().text, "Mine");
        assert!(read_line("style", "# Style").is_none());
    }
}
