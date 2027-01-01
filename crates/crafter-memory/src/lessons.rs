//! Lessons from mistakes (build spec, section 15). The same symptom always leads to the same
//! note, so a mistake that comes back is counted instead of being written down again.

use crafter_core::Result;

use crate::notes::{Field, Note, slug};
use crate::{Memory, writer};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lesson {
    pub symptom: String,
    pub cause: String,
    pub fix: String,
    pub verification: String,
    /// Crafter itself saw that the fix works.
    pub verified: bool,
    pub project: String,
    /// Where it happened, such as `run-0004`.
    pub run: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Learned {
    pub path: String,
    pub seen: u32,
}

/// From this many times on it is worth a rule.
const WORTH_A_RULE: u32 = 3;

/// The symptom without what differs each time: paths, numbers, ids, signs and case.
fn signature(symptom: &str) -> String {
    let is_id = |part: &str| {
        let hex = part.chars().all(|c| c.is_ascii_hexdigit());
        let digit = part.contains(|c: char| c.is_ascii_digit());
        digit && hex && (part.len() > 5 || part.parse::<u64>().is_ok())
    };
    let words = symptom
        .split_whitespace()
        .filter(|word| !word.contains(['\\', '/']));
    let parts = words.flat_map(|word| word.split(|c: char| !c.is_alphanumeric()));
    let kept: Vec<_> = parts
        .filter(|part| !part.is_empty() && !is_id(part))
        .map(str::to_lowercase)
        .collect();
    kept.join(" ")
}

impl Memory {
    /// Writes a lesson down, or counts it if it is known.
    pub fn learn(&self, lesson: &Lesson) -> Result<Learned> {
        let signature = signature(&lesson.symptom);
        let hash = writer::hash(signature.as_bytes());
        let name = format!("{}-{}", slug(&signature), &hash[..8]);
        let folder = format!("01-Memory/Lessons/{}", slug(&lesson.project));
        let path = self.path(&format!("{folder}/{name}.md"));

        let known = self.read(&path).ok();
        let seen = known
            .as_ref()
            .map_or(1, |note| 1 + note.text("seen").parse::<u32>().unwrap_or(1));
        let before = known.as_ref().and_then(|note| note.section("Occurrences"));
        let before = before.map_or(String::new(), |before| format!("{before}\n"));
        let when = format!(
            "{before}- {}: {}\n",
            lesson.run,
            lesson.symptom.replace('\n', " ")
        );
        let mut note = match known {
            // A fix that was seen to work is not replaced by a guess.
            Some(note) if note.text("status") == "active" && !lesson.verified => note,
            _ => note_of(lesson, &signature),
        };
        note.set("seen", Field::Text(seen.to_string()));
        let end = note.body.find("## Occurrences").unwrap_or(note.body.len());
        note.body = format!(
            "{}\n\n## Occurrences\n\n{when}",
            note.body[..end].trim_end()
        );
        self.save(&path, &note)?;

        if seen >= WORTH_A_RULE && note.text("status") == "active" {
            let rule = self.path(&format!("05-Inbox/Proposals/Rules/{name}.md"));
            if self.read(&rule).is_err() {
                self.save(&rule, &rule_of(lesson, &path))?;
            }
        }
        Ok(Learned { path, seen })
    }
}

fn first_line(text: &str) -> String {
    text.lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(80)
        .collect()
}

fn rule_of(lesson: &Lesson, path: &str) -> Note {
    let title = format!("Rule: {}", first_line(&lesson.fix));
    Note::new("proposal", &title, &lesson.fix)
        .with("status", "proposed")
        .with("project", &lesson.project)
        .with_body(format!(
            "This keeps happening: {}\n\nShould every agent always do this?\n\n{}\n\n\
             The lesson is [[{}]].\n",
            lesson.symptom,
            lesson.fix,
            path.trim_end_matches(".md")
        ))
}

fn note_of(lesson: &Lesson, signature: &str) -> Note {
    let status = if lesson.verified {
        "active"
    } else {
        "unverified"
    };
    let summary = format!(
        "{} Fix: {}",
        first_line(&lesson.symptom),
        first_line(&lesson.fix)
    );
    Note::new("lesson", &first_line(&lesson.symptom), &summary)
        .with("status", status)
        .with("project", &lesson.project)
        .with("symptom_sig", signature)
        .with_body(format!(
            "## Symptom\n\n{}\n\n## Cause\n\n{}\n\n## Fix\n\n{}\n\n## Verification\n\n{}\n",
            lesson.symptom, lesson.cause, lesson.fix, lesson.verification
        ))
}
