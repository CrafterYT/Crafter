//! Gives King its sessions, the notes and the open folder.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use crafter_core::Result;
use crafter_core::ids::{AgentId, RunId, SessionId};
use crafter_memory::{Learned, Lesson, Note, Request};
use crafter_orchestration::{Choice, Duty, Found, Office, Outcome, Project};
use crafter_permissions::{Asker, Gate};
use crafter_runtime::RuntimeEvent;
use tokio::sync::mpsc;

use crate::blueprint::Blueprint;
use crate::lanes::Lanes;
use crate::outside::Outside;
use crate::sessions::{Job, Sessions, no_claude};
use crate::vault::Vault;

pub(crate) struct Desk {
    pub(crate) sessions: Option<Arc<Sessions>>,
    pub(crate) vault: Arc<Vault>,
    pub(crate) gate: Arc<Gate>,
    pub(crate) lanes: Arc<Lanes>,
    pub(crate) blueprint: Arc<Blueprint>,
    pub(crate) outside: Arc<Outside>,
    /// The folder that is open in the window.
    pub(crate) project: Mutex<Option<PathBuf>>,
    pub(crate) max_hits: usize,
    pub(crate) brief_tokens: usize,
    pub(crate) memory_limit: usize,
    pub(crate) memory_floor: u64,
    pub(crate) stop_grace: Duration,
}

impl Desk {
    pub(crate) fn open(&self, project: Option<&Path>) {
        let mut open = self.project.lock().unwrap_or_else(PoisonError::into_inner);
        *open = project.map(Path::to_owned);
    }
}

/// About four letters make a token.
fn whole_size(vault: &Path, notes: &[crafter_memory::Remembered]) -> u64 {
    let size = |path: &str| std::fs::metadata(vault.join(path)).map_or(0, |note| note.len());
    notes.iter().map(|found| size(&found.hit.path)).sum::<u64>() / 4
}

#[async_trait::async_trait]
impl Office for Desk {
    async fn start(&self, duty: Duty) -> Result<(SessionId, mpsc::Receiver<RuntimeEvent>)> {
        if self.lends(&duty.role) {
            return self.outside.start(duty);
        }
        let sessions = self.sessions.as_ref().ok_or_else(no_claude)?;
        let mut instructions = duty.instructions;
        let (blueprint, role) = (self.blueprint.clone(), duty.role.clone());
        let about = tokio::task::spawn_blocking(move || blueprint.persona(&role)).await;
        if let Some(about) = about.ok().filter(|about| !about.is_empty()) {
            instructions.push_str(&format!("\n## About the user\n\n{about}"));
        }
        let job = Job {
            who: Asker {
                agent: duty.agent,
                role: duty.role,
                run: Some(duty.run),
            },
            folders: vec![duty.cwd.clone()],
            cwd: duty.cwd,
            scope: Some(duty.scope),
            instructions,
            prompt: duty.prompt,
            tools: duty.tools,
            shell: duty.shell,
            model: duty.choice.model,
            effort: duty.choice.effort,
            resume: None,
            request: Some(duty.request),
            keep_open: false,
            private: false,
            background: false,
            memory_limit: Some(self.memory_limit),
        };
        sessions.start(job).await
    }

    async fn stop(&self, session: &SessionId) {
        if self.outside.stop(session) {
            return;
        }
        if let Some(sessions) = &self.sessions {
            sessions.stop(session, self.stop_grace).await;
        }
    }

    fn lends(&self, role: &str) -> bool {
        self.outside.registry.works(role)
    }

    async fn accepted(&self, run: &RunId, step: usize) -> Result<()> {
        self.outside.accepted(run, step).await
    }

    fn has_room(&self) -> bool {
        crafter_process::free_memory().is_none_or(|free| free >= self.memory_floor)
    }

    fn project(&self, at: Option<&Path>) -> Option<Project> {
        let open = || {
            let open = self.project.lock();
            open.unwrap_or_else(PoisonError::into_inner).clone()
        };
        let path = at.map(Path::to_owned).or_else(open)?;
        let place = self.gate.look_at(&path.display().to_string()).ok()?;
        let name = path
            .file_name()
            .map_or_else(|| "project".into(), |name| name.to_string_lossy());
        Some(Project {
            name: name.into_owned(),
            zone: place.zone,
            path,
        })
    }

    fn choice(&self, agent: &AgentId) -> Choice {
        let pick = self.lanes.pick(&agent.0);
        let source = match (pick.by_user, pick.king_pick) {
            (true, _) => "set by you",
            (_, true) => "King's pick",
            _ => "default",
        };
        let label = match (&pick.model, pick.effort.applied) {
            (Some(model), Some(effort)) => format!("{model}, {}, {source}", effort.label()),
            (Some(model), None) => format!("{model}, {source}"),
            _ => format!("chosen by {}", self.lanes.route()),
        };
        Choice {
            model: pick.model,
            effort: pick.effort.applied,
            status: pick.effort,
            king_pick: pick.king_pick,
            by_user: pick.by_user,
            label,
        }
    }

    async fn learn(&self, lesson: Lesson) -> Option<Learned> {
        let memory = self.vault.memory()?;
        let learned = tokio::task::spawn_blocking(move || memory.learn(&lesson)).await;
        match learned.ok()? {
            Ok(learned) => Some(learned),
            Err(error) => {
                tracing::warn!(%error, "a lesson was not saved");
                None
            }
        }
    }

    async fn remember(&self, text: String, project: String) -> Option<Found> {
        let vault = self.vault.clone();
        let memory = vault.memory()?;
        let (max_hits, max_tokens) = (self.max_hits, self.brief_tokens);
        let work = move || {
            let request = Request {
                text: &text,
                project: Some(&project),
                max_hits,
                max_tokens,
            };
            let mut brief = memory.preflight(&request)?;
            brief
                .hits
                .retain(|found| !vault.is_withheld(&found.hit.path));
            let whole = whole_size(memory.vault(), &brief.hits);
            let saved = whole.saturating_sub(brief.tokens as u64);
            let searched = memory.status().notes;
            Ok::<_, crafter_core::CrafterError>(Found {
                brief,
                searched: searched.into(),
                saved,
            })
        };
        match tokio::task::spawn_blocking(work).await {
            Ok(Ok(found)) => Some(found),
            Ok(Err(error)) => {
                tracing::warn!(%error, "the notes could not be asked");
                None
            }
            Err(_) => None,
        }
    }

    async fn ended(&self, outcome: Outcome) {
        self.outside.ended(&outcome.run);
        let blueprint = self.blueprint.clone();
        let _ = tokio::task::spawn_blocking(move || blueprint.ended(outcome)).await;
    }

    async fn save(&self, path: String, note: Note) -> String {
        let vault = self.vault.clone();
        let inside = path.clone();
        let work = move || {
            let Some(memory) = vault.memory() else {
                return inside;
            };
            let path = memory.path(&inside);
            if let Err(error) = memory.save(&path, &note) {
                tracing::warn!(%error, "a note of a run was not saved");
            }
            path
        };
        tokio::task::spawn_blocking(work).await.unwrap_or(path)
    }

    async fn append(&self, path: String, new: Note, text: String) {
        let vault = self.vault.clone();
        let work = move || {
            let Some(memory) = vault.memory() else { return };
            if let Err(error) = memory.append(&memory.path(&path), || new, &text) {
                tracing::warn!(%error, "a line of a run was not saved");
            }
        };
        let _ = tokio::task::spawn_blocking(work).await;
    }
}
