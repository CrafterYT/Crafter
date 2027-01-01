//! Gives Herald its sessions, and the notes its conversations.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use crafter_core::bus::EventBus;
use crafter_core::event::{Event, Target, Zone};
use crafter_core::ids::{AgentId, SessionId};
use crafter_core::{CrafterError, Result};
use crafter_herald::{Choice, Exchange, Handoff, Host, Origin, Start};
use crafter_memory::Note;
use crafter_orchestration::{King, Office, Play, Project};
use crafter_permissions::{Asker, ShellPolicy};
use crafter_runtime::RuntimeEvent;
use jiff::tz::TimeZone;
use tokio::sync::mpsc;

use crate::blueprint::Blueprint;
use crate::lanes::Lanes;
use crate::office::Desk;
use crate::sessions::{Job, Sessions, no_claude};
use crate::vault::Vault;

pub(crate) struct Voice {
    pub(crate) bus: Arc<EventBus>,
    /// `None` if Claude Code is not installed.
    pub(crate) sessions: Option<Arc<Sessions>>,
    pub(crate) vault: Arc<Vault>,
    pub(crate) lanes: Arc<Lanes>,
    pub(crate) king: King,
    pub(crate) blueprint: Arc<Blueprint>,
    /// Knows the user's open folder.
    pub(crate) desk: Arc<Desk>,
    /// Where Herald is when no folder is open.
    pub(crate) folder: PathBuf,
    /// Where the Hand works.
    pub(crate) hand: PathBuf,
    pub(crate) memory_limit: usize,
    /// So much has to be free for one more session.
    pub(crate) memory_floor: u64,
    pub(crate) stop_grace: Duration,
}

const TOOLS: [&str; 9] = [
    "Read",
    "Grep",
    "Glob",
    "Edit",
    "Write",
    "NotebookEdit",
    "Bash",
    "WebSearch",
    "WebFetch",
];

impl Voice {
    /// The folder that the user has open, unless it is locked.
    fn project(&self) -> Option<Project> {
        let project = self.desk.project(None);
        project.filter(|project| project.zone != Zone::Red)
    }

    fn sessions(&self) -> Result<&Arc<Sessions>> {
        self.sessions.as_ref().ok_or_else(no_claude)
    }
}

#[async_trait::async_trait]
impl Host for Voice {
    async fn start(&self, start: Start) -> Result<(SessionId, mpsc::Receiver<RuntimeEvent>)> {
        let sessions = self.sessions()?;
        std::fs::create_dir_all(&self.folder).map_err(|e| {
            CrafterError::app("The folder of the chat could not be made.").with_source(e)
        })?;
        let place = match self.project() {
            Some(project) => format!(
                "You are in the folder that the user has open: {}. {}",
                project.path.display(),
                match project.zone {
                    Zone::Green => "You may change files and run commands in it.",
                    _ => "The user is asked before you change something or run a command in it.",
                }
            ),
            None => "The user has no folder open. To let you work on files, the user opens a \
                folder on the Launch page and gives it a zone on the Zones page."
                .into(),
        };
        let folder = start.choice.folder;
        let job = Job {
            who: Asker {
                agent: AgentId("herald".into()),
                role: "herald".into(),
                run: None,
            },
            folders: folder.iter().cloned().collect(),
            cwd: folder.unwrap_or_else(|| self.folder.clone()),
            instructions: format!("{}\n## Where you are\n\n{place}\n", start.instructions),
            prompt: start.prompt,
            tools: TOOLS.map(str::to_owned).to_vec(),
            shell: ShellPolicy::AllowInGreen,
            model: start.choice.model,
            effort: start.choice.effort,
            scope: None,
            resume: start.resume,
            // Which of them count is decided by each message.
            request: None,
            keep_open: start.keep_open,
            private: start.private,
            background: false,
            memory_limit: Some(self.memory_limit),
        };
        sessions.start(job).await
    }

    async fn send(&self, session: &SessionId, message: String) -> Result<()> {
        self.sessions()?.send(session, message).await
    }

    async fn stop(&self, session: &SessionId) {
        if let Ok(sessions) = self.sessions() {
            sessions.stop(session, self.stop_grace).await;
        }
    }

    fn has_room(&self) -> bool {
        crafter_process::free_memory().is_none_or(|free| free >= self.memory_floor)
    }

    fn choice(&self) -> Choice {
        let (model, effort) = self.lanes.choice(Target::Herald);
        Choice {
            name: self.lanes.assistant(),
            model,
            effort,
            route: self.lanes.route().into(),
            folder: self.project().map(|project| project.path),
        }
    }

    fn is_private(&self) -> bool {
        self.lanes.is_private()
    }

    fn about_user(&self) -> String {
        self.blueprint.persona("herald")
    }

    fn last_day(&self) -> String {
        self.blueprint.last_day()
    }

    fn remember(&self, section: &str, text: &str, origin: Origin) -> Result<()> {
        self.blueprint.remember(section, text, origin)
    }

    fn keep(&self, exchange: Exchange) {
        let (vault, bus) = (self.vault.clone(), self.bus.clone());
        tokio::task::spawn_blocking(move || {
            // Without a vault there is no place for it.
            let Some(memory) = vault.memory() else { return };
            let zone = TimeZone::system();
            let path = Exchange::path(exchange.at, &zone);
            let day = path.rsplit('/').next().unwrap_or(&path);
            let day = day.trim_end_matches(".md");
            let new = || {
                let title = format!("Conversation of {day}");
                Note::new(
                    "conversation",
                    &title,
                    "What you and your assistant said that day.",
                )
                .with_body(format!("# {title}\n"))
            };
            let kept = memory.append(&memory.path(&path), new, &exchange.render(&zone));
            if let Err(error) = kept {
                tracing::warn!(%error, "a conversation was not kept");
                let text = format!("This talk is not in your notes. {error}");
                bus.publish(None, Event::AppNotice { text });
            }
        });
    }

    async fn hand_over(&self, handoff: Handoff) -> Result<()> {
        let mut text = handoff.goal;
        if !handoff.why.is_empty() {
            text.push_str(&format!("\n\nWhy: {}", handoff.why));
        }
        if handoff.hand {
            std::fs::create_dir_all(&self.hand).map_err(|e| {
                CrafterError::app("The Hand has no folder to work in.").with_source(e)
            })?;
            return self
                .king
                .play(Play::task("hand", &text, Some(self.hand.clone())));
        }
        self.king.order(&handoff.title, &text)
    }
}
