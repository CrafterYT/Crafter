//! Turns a message into the row the thread shows. Every card shares one anatomy:
//! a title line, a sentence, details, and either buttons or the outcome.

use crafter_core::event::{Agent, Fields, MessageKind};
use serde_json::Value;
use slint::{ModelRc, SharedString, VecModel};

use crate::markdown;
use crate::slint_ui::{Action, Line, RowKind, Stat, ThreadRow, Tone};
use crate::store::{Message, Store, text};
use crate::vault;

pub fn row(store: &Store, message: &Message, inside: bool) -> ThreadRow {
    let fields = &message.inner.fields;
    let get = |name: &str| SharedString::from(text(fields, name));
    let status = text(fields, "status");
    let pending = status == "pending";
    let author = author(store, message);
    let mut row = ThreadRow {
        id: message.inner.id.0.as_str().into(),
        kind: RowKind::Card,
        indent: inside,
        who: author.name.as_str().into(),
        role: author.role.as_str().into(),
        short: author.short.as_str().into(),
        ..Default::default()
    };
    match message.inner.kind {
        MessageKind::User => {
            row.kind = RowKind::User;
            row.text = get("text");
        }
        MessageKind::Typing => row.kind = RowKind::Typing,
        MessageKind::Text => {
            row.kind = RowKind::Text;
            let (blocks, _) = markdown::blocks(text(fields, "text"));
            row.blocks = model(blocks.iter().map(vault::shown));
        }
        MessageKind::Chips => {
            row.kind = RowKind::Chips;
            row.actions = model(list(fields, "items").map(|chip| {
                let done = text(chip, "state") == "done";
                let label = match text(chip, "doneLabel") {
                    _ if !done => text(chip, "label"),
                    "" => "Done",
                    label => label,
                };
                Action {
                    id: text(chip, "id").into(),
                    label: label.into(),
                    icon: text(chip, "icon").into(),
                    done,
                    ..Default::default()
                }
            }));
        }
        MessageKind::Rungroup => run_header(store, fields, status, &mut row),
        MessageKind::Memory => {
            row.icon = "db".into();
            row.title = "Memory check before starting".into();
            row.note = slint::format!("{} ms", number(fields, "ms"));
            row.text = slint::format!(
                "Searched {} notes for \u{201c}{}\u{201d}",
                thousands(number(fields, "scanned")),
                text(fields, "query")
            );
            let hits: Vec<_> = list(fields, "hits").collect();
            row.result = slint::format!(
                "{} notes added to the brief, about {} tokens saved (estimate)",
                hits.len(),
                thousands(number(fields, "saved"))
            );
            row.result_icon = "check".into();
            row.result_tone = Tone::Green;
            row.lines = model(hits.into_iter().map(|hit| Line {
                kind: "note".into(),
                title: last_parts(text(hit, "path"), 2).into(),
                text: text(hit, "summary").into(),
                note: text(hit, "score").into(),
                ..Default::default()
            }));
        }
        MessageKind::Plan => {
            let steps: Vec<_> = plan_lines(fields).collect();
            let done = steps.iter().filter(|step| step.mark == "done").count();
            row.icon = "flag".into();
            row.title = "Plan".into();
            row.note = slint::format!("{done} of {} done", steps.len());
            row.lines = model(steps);
            if pending {
                (row.edge, row.washed) = (Tone::Yellow, true);
                row.actions = buttons(&[
                    ("start", "Start this plan", "primary"),
                    ("cancel", "Do not start", ""),
                ]);
            }
            if status == "cancelled" {
                outcome(&mut row, "Not started", false);
            }
        }
        MessageKind::Delegate => {
            row.icon = "hive".into();
            row.title = "Handed to the hive".into();
            row.lines = model(list(fields, "items").map(|item| {
                let agent = person(store, text(item, "agent"));
                Line {
                    kind: "agent".into(),
                    mark: agent.short.into(),
                    role: agent.role.into(),
                    title: agent.name.into(),
                    text: text(item, "task").into(),
                    note: Default::default(),
                }
            }));
        }
        MessageKind::Checkpoint => {
            row.edge = Tone::Green;
            row.title = slint::format!("Checkpoint {:02}", number(fields, "n"));
            row.tag = "Saved to vault".into();
            row.tag_tone = Tone::Green;
            row.note = slint::format!(
                "{} files · {} tokens so far",
                number(fields, "files"),
                thousands(number(fields, "tokens"))
            );
            row.lead = get("title");
            row.text = get("summary");
            row.lines = model([note_line(text(fields, "path"))]);
        }
        MessageKind::Approval => {
            row.icon = "shield".into();
            row.title = "Approval needed".into();
            row.tag = "Yellow zone".into();
            row.tag_tone = Tone::Yellow;
            row.lead = slint::format!("{} wants to {}", row.who, text(fields, "action"));
            row.path = get("path");
            row.boxed = get("reason");
            if pending {
                (row.edge, row.washed) = (Tone::Yellow, true);
                let mut choices = vec![
                    ("approve-once", "Approve once"),
                    ("allow-run", "Allow for this run"),
                    ("always", "Always allow this"),
                    ("deny", "Deny"),
                ];
                if fields.get("canRemember") == Some(&false.into()) {
                    choices.remove(2);
                }
                row.actions = decisions(&choices);
            }
            outcome(
                &mut row,
                match text(fields, "choice") {
                    "approve-once" => "Approved once",
                    "allow-run" => "Allowed for this run",
                    "always" => "Always allowed (Zones, Remembered)",
                    "deny" => "Denied",
                    _ if status == "cancelled" => "Cancelled",
                    _ => "",
                },
                text(fields, "choice") != "deny" && status != "cancelled",
            );
        }
        MessageKind::Access => {
            row.icon = "lock".into();
            row.title = "Locked-zone request".into();
            row.tag = "Red zone".into();
            row.tag_tone = Tone::Red;
            row.lead = slint::format!("{} asks to {}", row.who, text(fields, "action"));
            row.path = get("path");
            row.text = "Red means no, unless you are convinced.".into();
            row.quote = get("justification");
            let who = row.who.clone();
            row.lines = model(list(fields, "rounds").flat_map(move |round| {
                [("You", "question"), (who.as_str(), "answer")].map(|(title, part)| Line {
                    kind: "round".into(),
                    title: title.into(),
                    text: text(round, part).into(),
                    ..Default::default()
                })
            }));
            if pending {
                (row.edge, row.washed, row.challenge) = (Tone::Red, true, true);
                let reading = match fields.get("readOnly") == Some(&false.into()) {
                    true => "",
                    false => " read-only",
                };
                let timed = format!("Grant{reading}, {}", text(fields, "grantLasts"));
                row.actions = decisions(&[
                    ("grant-timed", &timed),
                    ("grant-once", "Grant once"),
                    ("deny", "Keep locked"),
                ]);
            }
            let granted = format!("Granted: {}", text(fields, "grant"));
            outcome(
                &mut row,
                match status {
                    "granted" => &granted,
                    "denied" => "Kept locked",
                    "cancelled" => "Cancelled",
                    _ => "",
                },
                status == "granted",
            );
        }
        MessageKind::Action => {
            let outbound = text(fields, "class") == "outbound";
            row.icon = if outbound { "mail" } else { "hand" }.into();
            row.title = if outbound {
                "Something will leave your PC"
            } else {
                "Risky action held"
            }
            .into();
            row.tag = get("classLabel");
            row.tag_tone = match text(fields, "class") {
                "destructive" => Tone::Red,
                _ => Tone::Yellow,
            };
            row.lead = slint::format!("{} wants to {}", row.who, text(fields, "detail"));
            row.boxed = get("preview");
            row.boxed_mono = true;
            if pending {
                (row.edge, row.washed) = (Tone::Yellow, true);
                row.actions = decisions(&[("approve-once", "Allow once"), ("deny", "Deny")]);
            }
            outcome(
                &mut row,
                match status {
                    "allowed" => "Allowed once",
                    "denied" => "Denied",
                    "cancelled" => "Cancelled",
                    _ => "",
                },
                status == "allowed",
            );
        }
        MessageKind::Error | MessageKind::Recovery => {
            let fixed = status == "resolved";
            row.icon = "alert".into();
            row.title = get("title");
            row.tag = get("errorClass");
            row.edge = if fixed { Tone::Green } else { Tone::Red };
            row.tag_tone = row.edge;
            row.washed = !fixed;
            row.text = get("detail");
            row.boxed = get("affected");
            match status {
                "resolved" => outcome(&mut row, text(fields, "resolution"), true),
                "recovering" => {
                    row.result = get("line");
                    row.result_icon = "refresh".into();
                }
                "needs-you" if message.inner.kind == MessageKind::Recovery => {
                    row.lines = model(strings(fields, "remaining").map(bullet));
                    let changed = strings(fields, "filesSince").count();
                    if changed > 0 {
                        row.note = slint::format!("{changed} files changed since then");
                    }
                    let mut actions = vec![("resume", "Go on", "primary")];
                    if fields.get("checkpointPath").is_some_and(Value::is_string) {
                        actions.push(("review", "Open the checkpoint", ""));
                    }
                    actions.push(("abandon", "Leave it", ""));
                    row.actions = buttons(&actions);
                }
                "needs-you" => {
                    row.actions = buttons(&[
                        ("retry", "Retry from the last checkpoint", "primary"),
                        ("skip", "Skip this step", ""),
                        ("stop", "Stop the task", "danger"),
                    ]);
                }
                _ => {}
            }
        }
        MessageKind::Lesson => {
            row.icon = "bulb".into();
            row.title = "Lesson saved".into();
            row.note = last_parts(text(fields, "path"), 1).into();
            row.lines = model(
                [("Symptom", "symptom"), ("Cause", "cause"), ("Fix", "fix")].map(
                    |(title, part)| Line {
                        kind: "field".into(),
                        title: title.into(),
                        text: text(fields, part).into(),
                        ..Default::default()
                    },
                ),
            );
            row.text = "Every agent searches lessons before it starts a task.".into();
        }
        MessageKind::Report => {
            row.edge = Tone::Green;
            row.icon = "check".into();
            row.title = get("title");
            row.stats = model(strings(fields, "stats").map(|stat| {
                let (value, label) = stat.split_once(' ').unwrap_or((stat, ""));
                Stat {
                    value: value.into(),
                    label: label.into(),
                }
            }));
            row.lines = model(strings(fields, "bullets").map(bullet));
            let mut actions = vec![("open", "Open report", "")];
            if fields.get("playbookable").and_then(Value::as_bool) == Some(true) {
                actions.push(("save-playbook", "Save as playbook", "primary"));
            }
            row.actions = buttons(&actions);
        }
        MessageKind::Handoff => {
            row.edge = Tone::Cherry;
            row.icon = "right".into();
            row.title = "Handing this to King".into();
            row.lead = get("title");
            match status {
                "sent" => row.note = "Sent".into(),
                "cancelled" => row.note = "Cancelled".into(),
                "undo" => {
                    row.undo = true;
                    row.actions = buttons(&[("undo", "Undo", "")]);
                }
                _ => {
                    row.actions = buttons(&[
                        ("send", "Send to King", "primary"),
                        ("not-now", "Not now", ""),
                    ]);
                }
            }
        }
        MessageKind::Brief => {
            row.edge = Tone::Cherry;
            row.icon = "sun".into();
            row.title = get("title");
            let mut lines = Vec::new();
            for section in list(fields, "sections") {
                lines.push(Line {
                    kind: "heading".into(),
                    title: text(section, "heading").into(),
                    ..Default::default()
                });
                lines.extend(strings(section, "items").map(bullet));
            }
            row.lines = model(lines);
        }
        MessageKind::Status => {
            row.icon = "hive".into();
            row.title = "Status".into();
            if store.agents.is_empty() {
                row.text = get("text");
            }
            row.lines = model(store.agents.iter().map(|agent| Line {
                kind: "agent".into(),
                mark: short(&agent.name).into(),
                role: agent.kind.as_str().into(),
                title: agent.name.as_str().into(),
                text: agent.task.as_str().into(),
                note: crate::view::state_label(agent.state).into(),
            }));
        }
        MessageKind::Proposal | MessageKind::Reminder | MessageKind::Connect => {
            row.icon = match message.inner.kind {
                MessageKind::Proposal => "bulb",
                MessageKind::Reminder => "bell",
                _ => "link",
            }
            .into();
            row.title = get("title");
            row.tag = get("type");
            row.tag_tone = Tone::Violet;
            row.text = get("why");
            if pending {
                row.actions = buttons(&[("accept", "Accept", "primary"), ("reject", "Reject", "")]);
            }
            outcome(
                &mut row,
                match status {
                    "accepted" => "Accepted",
                    "rejected" => "Rejected",
                    _ => "",
                },
                status == "accepted",
            );
        }
    }
    row
}

fn run_header(store: &Store, fields: &Fields, status: &str, row: &mut ThreadRow) {
    let run = text(fields, "run");
    let title = text(fields, "title");
    row.kind = RowKind::Run;
    row.run = run.into();
    row.open = store.is_run_open(run);
    row.done = number(fields, "done") as i32;
    row.total = number(fields, "total") as i32;
    if status == "running" && !row.open {
        row.title = store.live_line().into();
        row.note = title.into();
    } else {
        row.title = slint::format!("Run {} · {title}", run_number(run));
    }
    let (tag, tone) = match status {
        "done" => ("Done", Tone::Green),
        "halted" => ("Halted", Tone::Red),
        "failed" => ("Failed", Tone::Red),
        "cancelled" => ("Stopped", Tone::None),
        _ => ("Running", Tone::Cherry),
    };
    row.tag = tag.into();
    row.tag_tone = tone;
}

pub fn segment(id: &str, run: &str, title: &str, open: bool) -> ThreadRow {
    ThreadRow {
        id: id.into(),
        kind: RowKind::Segment,
        run: run.into(),
        title: slint::format!("Run {} continues", run_number(run)),
        note: title.into(),
        open,
        ..Default::default()
    }
}

/// One sentence for lists of what waits.
pub fn waiting_line(store: &Store, message: &Message) -> String {
    let who = author(store, message).name;
    let fields = &message.inner.fields;
    let file = last_parts(text(fields, "path"), 1);
    let action = text(fields, "action");
    match message.inner.kind {
        MessageKind::Access => format!("{who} asks to {action} {file} (locked)"),
        MessageKind::Action => format!("{who} wants to {}", text(fields, "detail")),
        _ => format!("{who} wants to {action} {file}"),
    }
}

/// One line per card, for the timeline of a run.
pub fn timeline_line(message: &Message) -> Option<String> {
    let fields = &message.inner.fields;
    Some(match message.inner.kind {
        MessageKind::Memory => "Memory checked".into(),
        MessageKind::Plan => "Plan ready".into(),
        MessageKind::Delegate => "Work handed out".into(),
        MessageKind::Checkpoint => format!(
            "Checkpoint {:02}: {}",
            number(fields, "n"),
            text(fields, "title")
        ),
        MessageKind::Approval => format!(
            "Asked to {} {}",
            text(fields, "action"),
            last_parts(text(fields, "path"), 1)
        ),
        MessageKind::Access => "Asked for a locked file".into(),
        MessageKind::Action => format!("Held: {}", text(fields, "classLabel")),
        MessageKind::Error | MessageKind::Recovery => text(fields, "title").into(),
        MessageKind::Lesson => "Lesson saved".into(),
        MessageKind::Report => format!("Report: {}", text(fields, "title")),
        _ => return None,
    })
}

pub fn plan_lines(fields: &Fields) -> impl Iterator<Item = Line> {
    list(fields, "steps").map(|step| Line {
        kind: "step".into(),
        mark: text(step, "state").into(),
        role: text(step, "role").into(),
        text: text(step, "title").into(),
        ..Default::default()
    })
}

pub struct Person {
    pub name: String,
    pub role: String,
    pub short: String,
}

fn author(store: &Store, message: &Message) -> Person {
    match message.text("agent") {
        "" => person(store, "herald"),
        id => person(store, id),
    }
}

pub fn person(store: &Store, id: &str) -> Person {
    if id == "herald" {
        return Person {
            name: store.assistant.clone(),
            role: id.into(),
            short: short(&store.assistant),
        };
    }
    match store.agents.iter().find(|a| a.id.0 == id) {
        Some(Agent { name, kind, .. }) => Person {
            name: name.clone(),
            role: kind.clone(),
            short: short(name),
        },
        None => {
            let mut letters = id.chars();
            let name: String = letters
                .next()
                .map(|first| first.to_uppercase().chain(letters).collect())
                .unwrap_or_default();
            Person {
                role: id.split('-').next().unwrap_or(id).into(),
                short: short(&name),
                name,
            }
        }
    }
}

/// Two characters for an avatar: `He`, or `B1` for `Builder-1`.
pub fn short(name: &str) -> String {
    match name.split_once('-') {
        Some((first, number)) => first
            .chars()
            .take(1)
            .chain(number.chars().take(1))
            .collect(),
        None => name.chars().take(2).collect(),
    }
}

pub fn run_number(run: &str) -> &str {
    run.strip_prefix("run-").unwrap_or(run)
}

/// The last `count` parts of a path.
pub fn last_parts(path: &str, count: usize) -> &str {
    let is_separator = |c| c == '/' || c == '\\';
    match path.rmatch_indices(is_separator).nth(count - 1) {
        Some((at, _)) => &path[at + 1..],
        None => path,
    }
}

pub fn thousands(number: u64) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

fn number(fields: &Fields, name: &str) -> u64 {
    fields.get(name).and_then(Value::as_u64).unwrap_or_default()
}

fn list<'a>(fields: &'a Fields, name: &str) -> impl Iterator<Item = &'a Fields> {
    let items = fields.get(name).and_then(Value::as_array);
    items.into_iter().flatten().filter_map(Value::as_object)
}

pub fn strings<'a>(fields: &'a Fields, name: &str) -> impl Iterator<Item = &'a str> {
    let items = fields.get(name).and_then(Value::as_array);
    items.into_iter().flatten().filter_map(Value::as_str)
}

fn bullet(text: &str) -> Line {
    Line {
        kind: "item".into(),
        text: text.into(),
        ..Default::default()
    }
}

fn note_line(path: &str) -> Line {
    Line {
        kind: "note".into(),
        title: last_parts(path, 3).into(),
        ..Default::default()
    }
}

fn buttons(actions: &[(&str, &str, &str)]) -> ModelRc<Action> {
    model(actions.iter().map(|(id, label, style)| Action {
        id: (*id).into(),
        label: (*label).into(),
        style: (*style).into(),
        ..Default::default()
    }))
}

/// Buttons whose answer goes to the permission engine. The first is the primary one.
fn decisions(choices: &[(&str, &str)]) -> ModelRc<Action> {
    model(choices.iter().enumerate().map(|(i, (id, label))| Action {
        id: (*id).into(),
        label: (*label).into(),
        style: if i == 0 { "primary" } else { "" }.into(),
        decides: true,
        ..Default::default()
    }))
}

fn outcome(row: &mut ThreadRow, result: &str, good: bool) {
    row.result = result.into();
    row.result_icon = if good { "check" } else { "x" }.into();
    row.result_tone = if good { Tone::Green } else { Tone::None };
}

fn model<T: Clone + 'static>(items: impl IntoIterator<Item = T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from_iter(items))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_paths_are_shortened() {
        assert_eq!(short("Builder-1"), "B1");
        assert_eq!(short("Crafter"), "Cr");
        assert_eq!(last_parts(r"D:\Uni\DSA\a.rs", 1), "a.rs");
        assert_eq!(last_parts("Hive/02/Brief.md", 2), "02/Brief.md");
        assert_eq!(last_parts("a.rs", 3), "a.rs");
        assert_eq!(thousands(1_204), "1,204");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1_000_000), "1,000,000");
    }

    #[test]
    fn an_unknown_agent_still_gets_a_name() {
        let person = person(&Store::default(), "builder-2");
        assert_eq!(
            (
                person.name.as_str(),
                person.role.as_str(),
                person.short.as_str()
            ),
            ("Builder-2", "builder", "B2")
        );
    }
}
