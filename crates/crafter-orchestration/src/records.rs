//! The notes of a run (build spec, sections 11.2, 11.3 and 14.1).

use std::fmt::Write;

use crafter_memory::{Brief, Note, slug};
use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::plan::{Plan, Step};
use crate::review::Seen;

/// Where the notes of one run are, inside Crafter's own folder.
pub(crate) struct Folders {
    pub run: String,
    pub tasks: String,
    pub task: String,
}

impl Folders {
    pub fn new(at: Timestamp, number: u32, project: &str) -> Self {
        let day = at
            .to_zoned_datetime(TimeZone::system())
            .strftime("%Y/%m/%d");
        let task = format!("T-{number:04}");
        Self {
            run: format!("04-Runs/{day}/run-{number:04}"),
            tasks: format!("02-Projects/{}/Tasks/{task}", slug(project)),
            task,
        }
    }

    pub fn step(&self, index: usize) -> String {
        format!("{}/{}", self.tasks, self.step_id(index))
    }

    pub fn step_id(&self, index: usize) -> String {
        format!("{}.{:02}", self.task, index + 1)
    }
}

pub(crate) fn bullets(items: &[String]) -> String {
    if items.is_empty() {
        return "None.\n".into();
    }
    items.iter().map(|item| format!("- {item}\n")).collect()
}

pub(crate) fn brief_text(brief: Option<&Brief>) -> String {
    let hits = brief.map(|brief| brief.hits.as_slice()).unwrap_or_default();
    if hits.is_empty() {
        return "No note fits this request.\n".into();
    }
    let line = |found: &crafter_memory::Remembered| {
        let hit = &found.hit;
        format!(
            "- {} ({}, {}): {}\n",
            hit.title, hit.kind, hit.path, hit.summary
        )
    };
    hits.iter().map(line).collect()
}

pub(crate) fn brief_note(brief: Option<&Brief>, title: &str) -> Note {
    let mut body = format!("## Notes that were found\n\n{}", brief_text(brief));
    if let Some(brief) = brief {
        body.push_str("\n## Why these\n\n");
        for found in &brief.hits {
            let _ = writeln!(
                body,
                "- {}: {} ({:.2})",
                found.hit.title, found.why, found.hit.score
            );
        }
        if !brief.flagged.is_empty() {
            let _ = write!(
                body,
                "\n## Left out as suspicious\n\n{}",
                bullets(&brief.flagged)
            );
        }
    }
    let summary = "What memory had to say before the run started.";
    Note::new("run", &format!("Memory for: {title}"), summary).with_body(body)
}

pub(crate) fn plan_note(plan: &Plan, title: &str, folders: &Folders) -> Note {
    let mut body = String::from("## Steps\n\n");
    for (index, step) in plan.steps.iter().enumerate() {
        let after: Vec<_> = step
            .depends_on
            .iter()
            .map(|on| folders.step_id(on - 1))
            .collect();
        let after = match after.is_empty() {
            true => String::new(),
            false => format!(" (after {})", after.join(", ")),
        };
        let id = folders.step_id(index);
        let _ = writeln!(body, "- {id} {}: {}{after}", step.role, step.title);
    }
    Note::new("run", &format!("Plan: {title}"), "The steps of this run.").with_body(body)
}

pub(crate) fn task_note(step: &Step, id: &str, run: &str, brief: &str) -> Note {
    let body = format!(
        "## Goal\n\n{}\n\n## Definition of done\n\n{}\n## Allowed folders\n\n{}\n\
         ## Memory brief\n\n{brief}\n## Model\n\n",
        step.goal,
        bullets(&step.done_when),
        match step.paths.is_empty() {
            true => "The project.\n".into(),
            false => bullets(&step.paths),
        },
    );
    Note::new("task", &step.title, &step.title)
        .with("task", id)
        .with("run", run)
        .with("agent", &step.role)
        .with_body(body)
}

pub(crate) struct Checkpoint<'a> {
    pub title: &'a str,
    pub summary: &'a str,
    pub next: &'a str,
    pub open: &'a [String],
    pub seen: &'a Seen,
}

pub(crate) fn checkpoint_note(point: &Checkpoint<'_>, id: &str, run: &str, agent: &str) -> Note {
    let files: Vec<_> = point
        .seen
        .files()
        .into_iter()
        .map(|file| format!("`{file}`"))
        .collect();
    let commands = point.seen.commands.iter();
    let ran: Vec<_> = commands
        .map(|(command, ok)| format!("`{command}` {}", if *ok { "went well" } else { "failed" }))
        .collect();
    let body = format!(
        "## Attempted\n\n{}\n\n## Changed\n\n{}\n\n## Files\n\n{}\n## Succeeded\n\n{}\n\
         ## Errors and open issues\n\n{}\n## Next\n\n{}\n",
        point.title,
        point.summary,
        bullets(&files),
        bullets(&ran),
        bullets(point.open),
        if point.next.is_empty() {
            "Nothing."
        } else {
            point.next
        },
    );
    Note::new("checkpoint", point.title, point.summary)
        .with("task", id)
        .with("run", run)
        .with("agent", agent)
        .with_body(body)
}
