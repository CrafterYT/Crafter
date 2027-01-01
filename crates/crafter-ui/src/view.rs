//! Copies the store into the models the window shows. Rows change in place, so scroll
//! positions and typed text survive every update.

use std::collections::HashMap;
use std::rc::Rc;

use crafter_core::event::{
    Agent, AgentState, Enforcement, Fields, FileActivity, FileState, HeraldState, MessageKind,
    Phase, Zone,
};
use crafter_core::model::EffortLevel;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde_json::Value;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::cards;
use crate::launch;
use crate::slint_ui::{
    AgentRow, BarRow, FileRow, Folder, InboxRow, JobRow, Line, MainWindow, Model as ModelRow,
    PlaybookRow, ProfileRow, Segment, TextRow, ThreadRow, TimelineRow, Tone, Ui,
};
use crate::store::{Dirty, Row, Selection, Store, text};

/// Rows a Home card has room for.
const CARD_ROWS: usize = 4;

pub struct View {
    thread: Rc<VecModel<ThreadRow>>,
    /// Built rows by message id, with the revisions they were built from.
    built: HashMap<String, (u64, ThreadRow)>,
    agents: Rc<VecModel<AgentRow>>,
    working: Rc<VecModel<AgentRow>>,
    waits: Rc<VecModel<TextRow>>,
    plan: Rc<VecModel<Line>>,
    timeline: Rc<VecModel<TimelineRow>>,
    files: Rc<VecModel<FileRow>>,
    writes: Rc<VecModel<TextRow>>,
    inbox: Rc<VecModel<InboxRow>>,
    playbooks: Rc<VecModel<PlaybookRow>>,
    zone: TimeZone,
}

impl View {
    pub fn new(window: &MainWindow) -> Self {
        let view = Self {
            thread: Rc::default(),
            built: HashMap::new(),
            agents: Rc::default(),
            working: Rc::default(),
            waits: Rc::default(),
            plan: Rc::default(),
            timeline: Rc::default(),
            files: Rc::default(),
            writes: Rc::default(),
            inbox: Rc::default(),
            playbooks: Rc::default(),
            zone: TimeZone::system(),
        };
        let ui = window.global::<Ui>();
        ui.set_thread(view.thread.clone().into());
        ui.set_agents(view.agents.clone().into());
        ui.set_working(view.working.clone().into());
        ui.set_waits(view.waits.clone().into());
        ui.set_plan(view.plan.clone().into());
        ui.set_timeline(view.timeline.clone().into());
        ui.set_files(view.files.clone().into());
        ui.set_vault_writes(view.writes.clone().into());
        ui.set_inbox(view.inbox.clone().into());
        ui.set_playbooks(view.playbooks.clone().into());
        view
    }

    pub fn refresh(&mut self, window: &MainWindow, store: &Store, dirty: Dirty) {
        let ui = window.global::<Ui>();
        if dirty.status {
            status(&ui, store);
        }
        if dirty.chat {
            self.show_thread(&ui, store);
        }
        if dirty.hive {
            self.show_hive(&ui, store);
        }
        if dirty.files {
            self.show_files(&ui, store);
        }
        if dirty.lists {
            self.show_lists(&ui, store);
        }
        if dirty.launch {
            launch::show(&ui, store);
        }
    }

    fn show_thread(&mut self, ui: &Ui, store: &Store) {
        if ui.get_assistant() != store.assistant {
            ui.set_assistant(store.assistant.as_str().into());
            self.built.clear();
        }
        let mut rows: Vec<ThreadRow> = store
            .thread()
            .into_iter()
            .map(|row| match row {
                Row::Message { index, inside } => {
                    let message = &store.messages[index];
                    let id = &message.inner.id.0;
                    // Run headers and names also depend on the agents.
                    let live = message.inner.kind == MessageKind::Rungroup;
                    match self.built.get(id) {
                        Some((revision, row)) if *revision == message.revision && !live => {
                            row.clone()
                        }
                        _ => {
                            let row = cards::row(store, message, inside);
                            self.built
                                .insert(id.clone(), (message.revision, row.clone()));
                            row
                        }
                    }
                }
                Row::Segment { id, run, open } => {
                    let title = store.run.as_ref().filter(|r| r.id.0 == run);
                    cards::segment(&id, &run, title.map_or("", |r| &r.title), open)
                }
            })
            .collect();
        for index in 1..rows.len() {
            rows[index - 1].joined = rows[index].indent;
        }
        if self.built.len() > 2 * store.messages.len() + 16 {
            self.built.retain(|id, _| store.message(id).is_some());
        }
        let grew = rows.len() > self.thread.row_count();
        sync(&self.thread, rows, |row| row.id.clone());
        if grew {
            ui.set_thread_end(ui.get_thread_end().wrapping_add(1));
        }

        let waits: Vec<_> = store.waiting().collect();
        ui.set_waiting(waits.len() as i32);
        let lines = waits.iter().take(CARD_ROWS).map(|message| TextRow {
            id: message.inner.id.0.as_str().into(),
            text: cards::waiting_line(store, message).into(),
            note: Default::default(),
            tone: if message.inner.kind == MessageKind::Access {
                Tone::Red
            } else {
                Tone::Yellow
            },
        });
        sync(&self.waits, lines.collect(), |row| row.id.clone());
    }

    fn show_hive(&self, ui: &Ui, store: &Store) {
        let mut agents: Vec<_> = store.agents.iter().filter(|a| a.kind != "herald").collect();
        agents.sort_by_key(|a| (a.kind != "king", order(a.state)));
        let works = |agent: &&&Agent| agent.kind == "hand" && agent.state == AgentState::Working;
        ui.set_hand_busy(agents.iter().any(|agent| works(&agent)));
        let now = Timestamp::now();
        let rows: Vec<_> = agents.iter().map(|agent| agent_row(agent, now)).collect();
        let busy = agents
            .iter()
            .zip(&rows)
            .filter(|(agent, _)| matches!(agent.state, AgentState::Working | AgentState::Waiting));
        let working = busy.map(|(_, row)| row.clone()).take(CARD_ROWS).collect();
        sync(&self.working, working, |row| row.id.clone());
        sync(&self.agents, rows, |row| row.id.clone());
        ui.set_herald_state(
            match store.herald {
                HeraldState::Ready => "ready",
                HeraldState::Thinking | HeraldState::WaitingMemory => "thinking",
                HeraldState::Streaming => "talking",
                HeraldState::Offline => "offline",
                HeraldState::Error => "error",
            }
            .into(),
        );

        let Some(run) = &store.run else { return };
        ui.set_run_note(slint::format!(
            "Run {} · started {}",
            cards::run_number(&run.id.0),
            self.clock(run.started, "%H:%M")
        ));
        let cards: Vec<_> = store
            .messages
            .iter()
            .filter(|m| m.group() == Some(run.id.0.as_str()))
            .collect();
        let plan = cards
            .iter()
            .rev()
            .find(|m| m.inner.kind == MessageKind::Plan);
        let steps = plan.map(|plan| cards::plan_lines(&plan.inner.fields).collect());
        sync(&self.plan, steps.unwrap_or_default(), |step| {
            step.text.clone()
        });
        let entries = cards.iter().rev().filter_map(|message| {
            Some(TimelineRow {
                time: self.clock(message.at, "%H:%M:%S").into(),
                role: cards::person(store, message.text("agent")).role.into(),
                text: cards::timeline_line(message)?.into(),
            })
        });
        sync(&self.timeline, entries.collect(), |entry| {
            slint::format!("{}{}", entry.time, entry.text)
        });
    }

    pub fn show_files(&self, ui: &Ui, store: &Store) {
        let filter = ui.get_file_filter();
        let files = store.files(&filter, &ui.get_file_query());
        let rows = files.into_iter().map(|file| file_row(store, file));
        sync(&self.files, rows.collect(), |row| row.path.clone());
        let counts = ["all", "in-use", "creating", "planned", "needs", "done"]
            .map(|filter| store.file_count(filter) as i32);
        ui.set_files_tracked(counts[0]);
        ui.set_file_counts(ModelRc::from(counts));
        let writes = store.writes.iter().map(|write| TextRow {
            id: write.path.as_str().into(),
            text: cards::last_parts(&write.path, 2).into(),
            note: self.clock(write.at, "%H:%M").into(),
            tone: Tone::None,
        });
        sync(&self.writes, writes.collect(), |row| row.id.clone());
    }

    fn show_lists(&self, ui: &Ui, store: &Store) {
        let inbox: Vec<_> = store.inbox.iter().map(inbox_row).collect();
        ui.set_proposals(inbox.iter().filter(|i| i.status == "proposed").count() as i32);
        sync(&self.inbox, inbox, |row| row.id.clone());
        ui.set_captures(store.captures.len() as i32);
        ui.set_capture_rows(model(store.captures.iter().map(|item| TextRow {
            id: text(item, "id").into(),
            text: text(item, "text").into(),
            note: text(item, "note").into(),
            tone: Tone::None,
        })));
        let playbooks = store.playbooks.iter().map(|item| PlaybookRow {
            id: text(item, "id").into(),
            title: text(item, "title").into(),
            note: text(item, "note").into(),
            proposed: text(item, "status") == "proposed",
            problem: text(item, "problem").into(),
            steps: cards::strings(item, "steps")
                .collect::<Vec<_>>()
                .join("\n")
                .into(),
        });
        sync(&self.playbooks, playbooks.collect(), |row| row.id.clone());
        ui.set_profile(model(store.profile.iter().map(|item| ProfileRow {
            id: text(item, "id").into(),
            kind: capital(text(item, "section")).into(),
            text: text(item, "text").into(),
            note: text(item, "source").into(),
        })));
        let rows = |items: &[Fields]| {
            model(items.iter().map(|item| TextRow {
                id: text(item, "id").into(),
                text: text(item, "text").into(),
                note: text(item, "note").into(),
                tone: Tone::None,
            }))
        };
        ui.set_learned(rows(&store.learned));
        ui.set_journal_days(rows(&store.days));
        ui.set_insights(bars(&store.insights));
        ui.set_today(bars(&store.today));

        let is_reminder = |item: &&_| text(item, "kind") == "reminder";
        let reminders = store
            .schedule
            .iter()
            .filter(is_reminder)
            .map(|item| TextRow {
                id: text(item, "id").into(),
                text: text(item, "name").into(),
                note: text(item, "next").into(),
                tone: Tone::Yellow,
            });
        let reminders: Vec<_> = reminders.collect();
        let jobs = store.schedule.iter().filter(|item| !is_reminder(item));
        let jobs: Vec<_> = jobs
            .map(|item| JobRow {
                id: text(item, "id").into(),
                name: text(item, "name").into(),
                when: text(item, "when").into(),
                next: text(item, "next").into(),
                last: text(item, "last").into(),
                runs_as: text(item, "runsAs").into(),
                own: item.get("own").and_then(|own| own.as_bool()) == Some(true),
                on: item.get("on").and_then(|on| on.as_bool()) != Some(false),
            })
            .collect();
        let next_job = jobs.iter().filter(|job| job.on).map(|job| TextRow {
            id: job.id.clone(),
            text: job.name.clone(),
            note: job.next.clone(),
            tone: Tone::None,
        });
        ui.set_coming_up(model(
            reminders.iter().cloned().chain(next_job).take(CARD_ROWS),
        ));
        ui.set_reminders(model(reminders));
        ui.set_jobs(model(jobs));

        crate::sheet::show(ui, store);
        ui.set_brief(model(
            cards::strings(&store.brief, "items").map(SharedString::from),
        ));
        ui.set_brief_note(text(&store.brief, "note").into());
        ui.set_yesterday(model(store.yesterday.iter().map(SharedString::from)));
        ui.set_recents(model(store.recents.iter().map(|path| Folder {
            name: cards::last_parts(path, 1).into(),
            path: path.as_str().into(),
        })));
    }

    fn clock(&self, at: Timestamp, format: &str) -> String {
        at.to_zoned_datetime(self.zone.clone())
            .strftime(format)
            .to_string()
    }
}

fn status(ui: &Ui, store: &Store) {
    let phase = store.presence.phase;
    ui.set_caption(store.presence.caption.as_str().into());
    ui.set_phase(
        match phase {
            Phase::Idle => "idle",
            Phase::Typing => "typing",
            Phase::Thinking => "thinking",
            Phase::Working => "working",
            Phase::Speaking => "speaking",
            Phase::Attention => "attention",
            Phase::Done => "done",
            Phase::Error => "error",
        }
        .into(),
    );
    ui.set_phase_tone(match phase {
        Phase::Idle => Tone::None,
        Phase::Typing | Phase::Thinking | Phase::Working | Phase::Speaking => Tone::Cherry,
        Phase::Attention => Tone::Yellow,
        Phase::Done => Tone::Green,
        Phase::Error => Tone::Red,
    });
    ui.set_halted(store.halted);
    ui.set_private(store.private);
    ui.set_health(store.health.as_deref().unwrap_or_default().into());
    ui.set_journal_paused(store.journal.get("paused").and_then(|on| on.as_bool()) == Some(true));
    ui.set_inbox_badge(store.badges.inbox as i32);
    ui.set_schedule_badge(store.badges.schedule as i32);
    ui.set_run_active(store.is_run_active());
    ui.set_run_title(store.run.as_ref().map_or("", |run| &run.title).into());
    if !store.runtime.is_empty() {
        let is = |name: &str| store.runtime.get(name).and_then(Value::as_bool) == Some(true);
        let lock = text(&store.runtime, "enforcement");
        let (note, tone) = if !is("installed") {
            ("not found", Tone::Red)
        } else if !is("signedIn") {
            ("not signed in", Tone::Yellow)
        } else if lock == "Partial lock" {
            (lock, Tone::Green)
        } else {
            (lock, Tone::Yellow)
        };
        ui.set_runtime(match text(&store.runtime, "route") {
            "" => "Claude Code".into(),
            route => slint::format!("Claude Code via {route}"),
        });
        ui.set_runtime_lock(slint::format!("· {note}"));
        ui.set_runtime_tone(tone);
    }
    show_model(ui, store);
}

/// The model row for whoever the composer talks to.
pub fn show_model(ui: &Ui, store: &Store) {
    let herald = ui.get_target() == "herald";
    let Selection { model: id, effort } = if herald {
        &store.herald_model
    } else {
        &store.hive_model
    };
    let known = store.models.iter().find(|m| text(m, "id") == id);
    ui.set_models(model(store.models.iter().map(|m| ModelRow {
        id: text(m, "id").into(),
        label: text(m, "label").into(),
        levels: levels(m).into(),
    })));
    let label = |selection: &Selection| {
        let known = store
            .models
            .iter()
            .find(|m| text(m, "id") == selection.model);
        let name = known.map_or(selection.model.as_str(), |m| text(m, "label"));
        match &selection.effort {
            Some(effort) => slint::format!("{name}, {}", effort.requested.label()),
            None => name.into(),
        }
    };
    ui.set_hive_model(label(&store.hive_model));
    ui.set_herald_model(label(&store.herald_model));
    let is_gateway = !text(&store.runtime, "route").is_empty();
    ui.set_route(if is_gateway { "omniroute" } else { "claude" }.into());
    ui.set_model(known.map_or(id.as_str(), |m| text(m, "label")).into());
    let support = known
        .and_then(|m| m.get("effort"))
        .and_then(|e| e.as_object());
    ui.set_efforts(model(EffortLevel::ALL.map(|level| {
        let label = level.label();
        let state = support.map_or("", |s| text(s, label));
        Segment {
            id: label.into(),
            label: label.into(),
            dimmed: state == "unavailable",
            tip: match state {
                "" | "native" => SharedString::new(),
                "unavailable" => slint::format!("{label} is not offered by this model"),
                other => slint::format!("Applied as {other} for this model"),
            },
        }
    })));
    let requested = effort.as_ref().map(|e| e.requested);
    ui.set_effort(requested.map_or("", EffortLevel::label).into());
    let note = effort.as_ref().and_then(|e| e.note.as_deref());
    ui.set_model_note_warns(note.is_some());
    ui.set_model_note(
        note.unwrap_or(if herald {
            "The chat uses this."
        } else {
            "King and agents without an override use this."
        })
        .into(),
    );
}

/// What each thinking level becomes with a model.
fn levels(model: &Fields) -> String {
    let support = model.get("effort").and_then(|e| e.as_object());
    let told = EffortLevel::ALL.map(|level| {
        let label = level.label();
        match support.map_or("", |s| text(s, label)) {
            "" | "native" => label.to_owned(),
            "unavailable" => format!("{label}: not offered"),
            other => format!("{label}: works as {other}"),
        }
    });
    told.join(" · ")
}

fn order(state: AgentState) -> u8 {
    match state {
        AgentState::Working | AgentState::Starting => 1,
        AgentState::Waiting => 2,
        AgentState::Paused => 3,
        AgentState::Queued => 4,
        AgentState::Idle => 5,
        AgentState::Stopping | AgentState::Stopped | AgentState::Error => 6,
    }
}

pub fn state_label(state: AgentState) -> &'static str {
    match state {
        AgentState::Queued => "Queued",
        AgentState::Starting => "Starting",
        AgentState::Working => "Working",
        AgentState::Waiting => "Needs you",
        AgentState::Paused => "Paused",
        AgentState::Stopping => "Stopping",
        AgentState::Stopped => "Stopped",
        AgentState::Idle => "Idle",
        AgentState::Error => "Error",
    }
}

fn agent_row(agent: &Agent, now: Timestamp) -> AgentRow {
    let (key, tone) = match agent.state {
        AgentState::Working | AgentState::Starting => ("working", Tone::Cherry),
        AgentState::Waiting => ("waiting", Tone::Yellow),
        AgentState::Paused => ("paused", Tone::None),
        AgentState::Stopped | AgentState::Stopping => ("stopped", Tone::Red),
        AgentState::Error => ("error", Tone::Red),
        AgentState::Queued | AgentState::Idle => ("idle", Tone::None),
    };
    let source = if agent.model_override.is_some() {
        "set by you"
    } else if agent.king_pick {
        "King's pick"
    } else {
        "default"
    };
    let model = agent.model_override.as_ref().or(agent.model.as_ref());
    AgentRow {
        id: agent.id.0.as_str().into(),
        name: agent.name.as_str().into(),
        role: agent.kind.as_str().into(),
        short: cards::short(&agent.name).into(),
        subtitle: match model {
            Some(model) => slint::format!("{} · {model} ({source})", agent.role),
            None => agent.role.as_str().into(),
        },
        state: key.into(),
        state_label: state_label(agent.state).into(),
        tone,
        task: agent.task.as_str().into(),
        progress: f32::from(agent.progress.min(100)) / 100.0,
        bar: match agent.state {
            AgentState::Waiting => Tone::Yellow,
            AgentState::Stopped | AgentState::Error => Tone::Red,
            _ if agent.progress >= 100 => Tone::Green,
            _ => Tone::Cherry,
        },
        elapsed: agent
            .start
            .map(|start| {
                let seconds = now.duration_since(start).as_secs().max(0);
                slint::format!("{:02}:{:02}", seconds / 60, seconds % 60)
            })
            .unwrap_or_default(),
        tokens: match agent.tokens {
            0 => SharedString::new(),
            tokens => slint::format!("{:.1}k tokens", tokens as f64 / 1000.0),
        },
        lock: match agent.enforcement {
            Some(Enforcement::Hard) => "Hard lock",
            Some(Enforcement::Partial) => "Partial lock",
            Some(Enforcement::Advisory) => "Advisory",
            None => "",
        }
        .into(),
        works: matches!(
            agent.state,
            AgentState::Working | AgentState::Waiting | AgentState::Paused
        ),
        model: agent.model_override.as_deref().unwrap_or_default().into(),
        looping: agent.looping,
        log: agent.log[agent.log.len().saturating_sub(4)..]
            .join("\n")
            .into(),
    }
}

fn file_row(store: &Store, file: &FileActivity) -> FileRow {
    let name = cards::last_parts(&file.path, 1);
    let folder = file.path[..file.path.len() - name.len()].trim_end_matches(['\\', '/']);
    let (label, state, tone) = match file.state {
        FileState::Planned => ("Planned", "planned", Tone::None),
        FileState::Creating => ("Creating", "creating", Tone::Violet),
        FileState::InUse => ("In use", "in-use", Tone::Cherry),
        FileState::Awaiting => ("Needs approval", "awaiting", Tone::Yellow),
        FileState::Blocked => ("Blocked", "blocked", Tone::Red),
        FileState::Done => ("Done", "done", Tone::Green),
    };
    let (zone, zone_label) = match file.zone {
        Zone::Green => (Tone::Green, "Green zone"),
        Zone::Yellow => (Tone::Yellow, "Yellow zone"),
        Zone::Red => (Tone::Red, "Red zone"),
    };
    let agent = cards::person(store, &file.agent.0).name;
    FileRow {
        path: file.path.as_str().into(),
        name: name.into(),
        folder: elide_left(folder, 26).into(),
        ext: name
            .rsplit_once('.')
            .map(|(_, ext)| ext.chars().take(4).collect::<String>().to_lowercase())
            .unwrap_or_default()
            .into(),
        state: state.into(),
        state_label: label.into(),
        tone,
        zone,
        zone_label: zone_label.into(),
        detail: slint::format!("{agent} · {} · {zone_label}\n{}", file.op, file.path),
    }
}

fn capital(word: &str) -> String {
    let mut letters = word.chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    first.chain(letters).collect()
}

fn bars(items: &[Fields]) -> ModelRc<BarRow> {
    let mut before = "";
    model(items.iter().map(|item| {
        let group = text(item, "group");
        let head = !std::mem::replace(&mut before, group).eq(group);
        BarRow {
            group: group.into(),
            head,
            text: text(item, "text").into(),
            note: text(item, "note").into(),
            share: item.get("share").and_then(|n| n.as_i64()).unwrap_or(0) as i32,
        }
    }))
}

fn inbox_row(item: &Fields) -> InboxRow {
    let kind = text(item, "type");
    InboxRow {
        id: text(item, "id").into(),
        kind: kind.into(),
        tone: match kind {
            "Fact" => Tone::Cherry,
            "Skill" => Tone::Violet,
            _ => Tone::Green,
        },
        title: text(item, "title").into(),
        why: match text(item, "source") {
            "" => text(item, "why").into(),
            source => slint::format!("{} · {source}", text(item, "why")),
        },
        status: text(item, "status").into(),
        reason: text(item, "reason").into(),
    }
}

/// Keeps the end of a path, which says more than its start.
fn elide_left(path: &str, limit: usize) -> String {
    let length = path.chars().count();
    if length <= limit {
        return path.into();
    }
    let end: String = path.chars().skip(length - limit + 1).collect();
    format!("\u{2026}{end}")
}

pub fn model<T: Clone + 'static>(items: impl IntoIterator<Item = T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from_iter(items))
}

/// Makes `model` equal to `wanted` with as few changes as it can: rows that stay are
/// updated only when they differ.
pub(crate) fn sync<T: Clone + PartialEq + 'static, K: Eq + std::hash::Hash>(
    model: &VecModel<T>,
    wanted: Vec<T>,
    key: impl Fn(&T) -> K,
) {
    let keys: std::collections::HashSet<_> = wanted.iter().map(&key).collect();
    for index in (0..model.row_count()).rev() {
        if model
            .row_data(index)
            .is_some_and(|row| !keys.contains(&key(&row)))
        {
            model.remove(index);
        }
    }
    for (index, row) in wanted.iter().enumerate() {
        match model.row_data(index) {
            Some(old) if old == *row => {}
            Some(old) if key(&old) == key(row) => model.set_row_data(index, row.clone()),
            _ => model.insert(index, row.clone()),
        }
    }
    while model.row_count() > wanted.len() {
        model.remove(model.row_count() - 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn syncing_reaches_the_wanted_rows_and_keeps_the_ones_that_stay() {
        let model = VecModel::from(vec!["a", "b", "c", "d"]);
        for wanted in [
            vec!["a", "c", "d"],
            vec!["d", "a", "x", "c"],
            vec![],
            vec!["z", "y"],
        ] {
            sync(&model, wanted.clone(), |row| *row);
            assert_eq!(model.iter().collect::<Vec<_>>(), wanted);
        }
    }

    #[test]
    fn long_folders_keep_their_end() {
        assert_eq!(elide_left(r"D:\Uni", 26), r"D:\Uni");
        assert_eq!(elide_left("abcdef", 4), "\u{2026}def");
    }
}
