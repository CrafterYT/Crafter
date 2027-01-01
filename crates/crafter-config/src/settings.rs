//! `settings.toml`. Every field is explained in `defaults/settings.toml`.

use std::collections::BTreeMap;
use std::path::PathBuf;

use crafter_core::model::EffortLevel;
use crafter_core::preferences::{OrbTier, UiPreferences};
use serde::Deserialize;

macro_rules! section {
    ($($name:ident { $($field:ident: $ty:ty),+ $(,)? })+) => {$(
        #[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
        #[serde(deny_unknown_fields)]
        pub struct $name { $(pub $field: $ty),+ }
    )+};
}

section! {
    Settings {
        vault: Vault,
        profile: Profile,
        route: Route,
        runtime: Runtime,
        task: Task,
        routing: Routing,
        agents: BTreeMap<String, String>,
        king: King,
        herald: Herald,
        steward: Steward,
        review: Review,
        memory: Memory,
        index: Index,
        self_profile: SelfProfile,
        workflow: Workflow,
        process: Process,
        loop_guard: LoopGuard,
        journal: Journal,
        pc: Pc,
        trash: Trash,
        logs: Logs,
        events: Events,
        ui: UiPreferences,
        profiles: Profiles,
    }
    Vault { path: PathBuf, subtree: String, id: String }
    Profile { active: DeviceProfile }
    Route { active: ModelRoute, omniroute: OmniRoute }
    Runtime { claude: PathBuf }
    OmniRoute { base_url: String, model: String, auth_token: String }
    Task { budget_tokens: u64, budget_minutes: u32 }
    Routing { fast_roles: Vec<String> }
    King { confirm_plan_over_steps: u32, confirm_budget_tokens: u64, model: String, effort: EffortLevel }
    Herald { name: String, idle_close_minutes: u32, model: String, effort: EffortLevel, private: bool }
    Steward { daily_runs: u32, daily_tokens: u64, max_minutes_per_run: u32 }
    Review { min_change_lines: u32, max_rounds: u32 }
    Memory { max_hits: usize, brief_tokens: u32 }
    Index { max_file_bytes: u64 }
    SelfProfile { prompt_chars: usize, agent_prompt_chars: usize, propose_facts: bool }
    Workflow { min_repeat: u32 }
    Pc {
        hand: bool,
        risky_words: Vec<String>,
        press_enter: bool,
        domains: Vec<String>,
        apps: BTreeMap<String, String>,
    }
    Process {
        start_timeout_s: u64,
        idle_timeout_s: u64,
        stop_grace_s: u64,
        shutdown_grace_s: u64,
        max_line_bytes: usize,
        max_output_bytes: usize,
    }
    LoopGuard {
        max_identical: u32,
        window: usize,
        poll_budget: u32,
        max_calls_without_checkpoint: u32,
    }
    Journal { paused: bool, private_apps: Vec<String>, idle_seconds: u64, raw_retention_days: u32 }
    Trash { retention_days: u32 }
    Logs { level: LogLevel, max_file_mb: u64, max_files: usize, session_retention_days: u32 }
    Events { queue: usize, commands: usize }
    Profiles { featherweight: Limits, balanced: Limits, performance: Limits }
    Limits {
        max_concurrent_sessions: usize,
        herald_keep_warm: bool,
        worker_threads: usize,
        blocking_threads: usize,
        orb_tier: OrbTier,
        ui_event_hz: u32,
        reconcile_minutes: u32,
        journal_sample_seconds: u64,
        session_memory_floor_mb: u64,
        session_memory_cap_mb: u64,
        total_memory_mb: u64,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceProfile {
    Featherweight,
    Balanced,
    Performance,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelRoute {
    Claude,
    Omniroute,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

impl Settings {
    /// The limits of the active device profile.
    pub fn limits(&self) -> &Limits {
        match self.profile.active {
            DeviceProfile::Featherweight => &self.profiles.featherweight,
            DeviceProfile::Balanced => &self.profiles.balanced,
            DeviceProfile::Performance => &self.profiles.performance,
        }
    }

    /// Values that would stop the app from working at all.
    pub(crate) fn problem(&self) -> Option<&'static str> {
        let limits = self.limits();
        if limits.worker_threads == 0 || limits.blocking_threads == 0 {
            return Some("worker_threads and blocking_threads must be at least 1");
        }
        if self.events.queue == 0 || self.events.commands == 0 {
            return Some("events.queue and events.commands must be at least 1");
        }
        if self.ui.orb_behind > 30 {
            return Some("ui.orb_behind must be between 0 and 30");
        }
        if ![72, 88, 112].contains(&self.ui.floating_size) {
            return Some("ui.floating_size must be 72, 88 or 112");
        }
        if [&self.ui.window_at, &self.ui.floating_at]
            .iter()
            .any(|at| !matches!(at.len(), 0 | 2))
        {
            return Some("ui.window_at and ui.floating_at must be empty or have two numbers");
        }
        if self.logs.max_file_mb == 0 || self.logs.max_files == 0 {
            return Some("logs.max_file_mb and logs.max_files must be at least 1");
        }
        None
    }
}
