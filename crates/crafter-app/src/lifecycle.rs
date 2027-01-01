//! Start-up and shutdown (build spec, sections 26.2 and 27.4).

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use crafter_bridge::instance::{Handoff, Listener};
use crafter_config::{DeviceProfile, Paths, Settings, load_models, load_settings, read_document};
use crafter_core::board::Board;
use crafter_core::bus::{EventBus, RecvError};
use crafter_core::clock::{Clock, SystemClock};
use crafter_core::event::{Event, ShowWhat};
use crafter_core::facade::{Command, UiFacade};
use crafter_core::launch::LaunchCommand;
use crafter_core::{CrafterError, Result};
use crafter_herald::Herald;
use crafter_launch::{Launchpad, WindowsDesktop};
use crafter_orchestration::{King, Limits, LoopLimits, load_roles};
use crafter_permissions::fsops;
use crafter_runtime::claude_code::{ClaudeCode, Route};
use tokio::runtime::Runtime;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tracing_appender::non_blocking::WorkerGuard;

use crate::backup;
use crate::blueprint::Blueprint;
use crate::claude::{self, Status};
use crate::comforts::Comforts;
use crate::core_loop::{AppFacade, Core};
use crate::daily::Daily;
use crate::extensions::Extensions;
use crate::hand::Hand;
use crate::hotkeys::Hotkeys;
use crate::lanes::Lanes;
use crate::logging;
use crate::office::Desk;
use crate::output::OutputLog;
use crate::outside::Outside;
use crate::sessions::Sessions;
use crate::terminals::Terminals;
use crate::vault::Vault;
use crate::voice::Voice;
use crate::wires::Wires;
use crate::zones;

/// How long the start-up of the window is left alone.
const SETTLE: Duration = Duration::from_secs(3);

pub struct App {
    pub settings: Settings,
    facade: Arc<AppFacade>,
    stop: CancellationToken,
    runtime: Runtime,
    // Last, so messages logged while the rest shuts down are still written.
    _logs: WorkerGuard,
}

/// Threads for listening to other programs, on top of the ones for work. Windows needs two
/// for every open session, for as long as it is open. With none left over, nothing can be
/// written to a session either, and it waits for ever. Unused threads do not exist.
const LISTENING_THREADS: usize = 64;

/// The threads of the core. The end-to-end tests use the same.
pub(crate) fn workers(limits: &crafter_config::Limits) -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(limits.worker_threads)
        .max_blocking_threads(limits.blocking_threads + LISTENING_THREADS)
        .thread_name("crafter-core")
        .enable_all()
        .build()
}

impl App {
    /// Starts everything behind the window. Call once per process.
    pub fn start(paths: &Paths, other_starts: Listener) -> Result<Self> {
        let restored = backup::restore(paths);
        let settings = load_settings(&paths.settings())?;
        let logs = logging::init(&paths.logs(), &settings.logs)?;
        let limits = settings.limits();
        let runtime = workers(limits).map_err(|e| {
            CrafterError::app("Crafter could not start its workers.").with_source(e)
        })?;

        let bus = Arc::new(EventBus::new(Arc::new(SystemClock), settings.events.queue));
        let (commands, receiver) = mpsc::channel(settings.events.commands);
        let stop = CancellationToken::new();
        let vault = Arc::new(Vault::start(&settings, paths, bus.clone()));
        let board = Arc::new(Board::new(bus.clone()));
        let gate = Arc::new(zones::open(paths, board.clone()));
        gate.lock_always(&vault.marker());
        let light = settings.profile.active == DeviceProfile::Featherweight;
        let output = Arc::new(OutputLog::new(
            bus.clone(),
            Arc::default(),
            if light { 5_000 } else { 20_000 },
        ));
        let claude = claude::program(&settings);
        let extensions = Extensions::new(claude.clone(), paths.config.join("skills.json"));
        let route = Route::from(claude::route(&settings));
        let terminals = Arc::new(Terminals::new(
            bus.clone(),
            if light { 2_000 } else { 10_000 },
            claude.clone(),
            route.clone(),
        ));
        let options =
            claude.map(|program| claude::options(&settings, paths, program, route.clone()));
        let (wires, unwired) = Wires::new(&settings, paths, bus.clone());
        let wires = Arc::new(wires);
        // The pipe for the agents is served by tokio.
        let entered = runtime.enter();
        let sessions = options.clone().and_then(|options| {
            let claude = Arc::new(ClaudeCode::new(options, Arc::default()));
            Sessions::new(
                claude,
                gate.clone(),
                vault.clone(),
                (wires.clone(), Hand::new(&settings)),
                output.clone(),
            )
            .inspect_err(|error| tracing::error!(%error, "no sessions"))
            .ok()
            .map(Arc::new)
        });
        // A mistake in the user's file must not keep Crafter from starting.
        let (models, unread) = match load_models(&paths.models()) {
            Ok(models) => (models, None),
            Err(error) => (load_models(Path::new("")).unwrap_or_default(), Some(error)),
        };
        let lanes = Arc::new(Lanes::new(
            bus.clone(),
            &settings,
            paths.settings(),
            models,
            route,
        ));
        lanes.set_route();
        vault.withhold(lanes.is_gateway());
        let users = read_document(&paths.agents()).map(|file| file.to_string());
        let (roles, unknown) = match users.and_then(|users| load_roles(&users)) {
            Ok(roles) => (roles, None),
            // Without its rules nobody works.
            Err(error) => (Vec::new(), Some(error)),
        };
        let blueprint = Arc::new(Blueprint::new(&settings, paths, &vault, &roles));
        let (outside, unlent) = Outside::new(
            paths,
            gate.clone(),
            bus.clone(),
            output.clone(),
            (limits.session_memory_cap_mb as usize) << 20,
        );
        let outside = Arc::new(outside);
        let desk = Arc::new(Desk {
            outside: outside.clone(),
            blueprint: blueprint.clone(),
            sessions: sessions.clone(),
            vault: vault.clone(),
            gate: gate.clone(),
            lanes: lanes.clone(),
            project: Mutex::default(),
            max_hits: settings.memory.max_hits,
            brief_tokens: settings.memory.brief_tokens as usize,
            memory_limit: (limits.session_memory_cap_mb as usize) << 20,
            memory_floor: limits.session_memory_floor_mb << 20,
            stop_grace: Duration::from_secs(settings.process.stop_grace_s),
        });
        let circles = &settings.loop_guard;
        let bounds = Limits {
            concurrent: limits.max_concurrent_sessions,
            confirm_steps: settings.king.confirm_plan_over_steps as usize,
            task_tokens: settings.task.budget_tokens,
            task_time: Duration::from_secs(u64::from(settings.task.budget_minutes) * 60),
            review_lines: settings.review.min_change_lines as usize,
            review_rounds: settings.review.max_rounds as usize,
            loops: LoopLimits {
                max_identical: circles.max_identical as usize,
                window: circles.window,
                poll_budget: circles.poll_budget as usize,
                max_calls_without_checkpoint: circles.max_calls_without_checkpoint as usize,
            },
            state: paths.state.join("king.json"),
        };
        let clock = Arc::new(SystemClock);
        let king = King::new(desk.clone(), board.clone(), clock, roles, bounds);
        let voice = Voice {
            king: king.clone(),
            blueprint: blueprint.clone(),
            bus: bus.clone(),
            sessions: sessions.clone(),
            vault: vault.clone(),
            lanes: lanes.clone(),
            desk: desk.clone(),
            folder: paths.herald(),
            hand: paths.hand(),
            memory_limit: (limits.session_memory_cap_mb as usize) << 20,
            memory_floor: limits.session_memory_floor_mb << 20,
            stop_grace: Duration::from_secs(settings.process.stop_grace_s),
        };
        let habits = crafter_herald::Options {
            keep_warm: limits.herald_keep_warm,
            idle_close: Duration::from_secs(u64::from(settings.herald.idle_close_minutes) * 60),
            state: paths.state.join("herald.json"),
        };
        let clock = Arc::new(SystemClock);
        let herald = Herald::new(Arc::new(voice), board.clone(), clock, habits);
        if let Some(sessions) = &sessions {
            sessions.serve(herald.clone(), king.clone(), lanes.clone());
        }
        let (daily, unplanned) = Daily::new(
            &settings,
            paths,
            (&board, &vault, &lanes, &blueprint),
            sessions.clone(),
            Arc::new(SystemClock),
        )?;
        let daily = Arc::new(daily);
        drop(entered);
        let facade = Arc::new(AppFacade {
            commands,
            bus,
            vault: vault.clone(),
            gate: gate.clone(),
            terminals: terminals.clone(),
            logs: paths.sessions(),
            workers: runtime.handle().clone(),
        });

        let pressed = facade.clone();
        let hotkeys = Hotkeys::start(move |owner| {
            ask(&pressed, LaunchCommand::Pressed(owner));
        })?;
        let tabs = facade.terminals.clone();
        let desktop = WindowsDesktop {
            run: Box::new(move |item, program, args| tabs.run(item, program, args)),
            set_hotkey: Box::new(move |owner, keys| hotkeys.set(owner, keys)),
        };
        let (launchpad, mut problems) = Launchpad::open(paths, Arc::new(desktop));
        problems.extend(restored.err());
        problems.extend(unread);
        problems.extend(unknown);
        problems.extend(unplanned);
        problems.extend(unwired);
        problems.extend(unlent);
        desk.open(launchpad.project().map(Path::new));
        for problem in &problems {
            tracing::warn!(%problem, "a file of the user cannot be read");
        }
        let status = Arc::new(Mutex::new(Status::default()));
        let core = Core {
            bus: facade.bus.clone(),
            settings: paths.settings(),
            launchpad,
            board,
            lanes,
            herald,
            king,
            desk,
            blueprint: blueprint.clone(),
            daily: daily.clone(),
            wires,
            outside: outside.clone(),
            extensions: Arc::new(extensions),
            comforts: Arc::new(Comforts::new(paths.clone())),
            vault,
            gate,
            terminals,
            output: output.clone(),
            sessions,
            runtime: status.clone(),
            stop_grace: Duration::from_secs(settings.process.stop_grace_s),
            problem: problems.first().map(ToString::to_string),
            halted: false,
            scratch: paths.state.join("check"),
            hand: paths.hand(),
        };
        core.king.recover();
        runtime.spawn(core.run(receiver, stop.clone()));
        runtime.spawn(daily.watch(stop.clone()));
        runtime.spawn(outside.watch(stop.clone()));
        // The notes can also change in Obsidian.
        let mut events = facade.bus.subscribe();
        runtime.spawn(async move {
            loop {
                match events.recv().await {
                    Ok(envelope) if matches!(envelope.event, Event::VaultStatus(_)) => {
                        let blueprint = blueprint.clone();
                        tokio::task::spawn_blocking(move || blueprint.publish());
                    }
                    Err(RecvError::Closed) => return,
                    _ => {}
                }
            }
        });

        let (bus, scratch) = (facade.bus.clone(), paths.state.join("self-test"));
        runtime.spawn(async move {
            // The window comes first.
            tokio::time::sleep(SETTLE).await;
            let tell = |now: Status| {
                bus.publish(None, now.event());
                *status.lock().unwrap_or_else(PoisonError::into_inner) = now;
            };
            claude::check(options, &scratch, tell).await;
        });
        let (sessions, days) = (paths.sessions(), settings.logs.session_retention_days);
        runtime.spawn_blocking(move || forget_old(&sessions, days));
        let (trash, days) = (paths.trash(), settings.trash.retention_days);
        runtime.spawn_blocking(move || fsops::purge(&trash, days, SystemClock.now()));

        let (log, mut events) = (output, facade.bus.subscribe());
        runtime.spawn(async move {
            loop {
                match events.recv().await {
                    Ok(envelope) => log.note(&envelope.event),
                    Err(RecvError::Lagged) => {}
                    Err(RecvError::Closed) => return,
                }
            }
        });

        let received = facade.clone();
        other_starts.listen(move |message| received.hand_off(message))?;

        tracing::info!(
            version = env!("CARGO_PKG_VERSION"),
            profile = ?settings.profile.active,
            portable = paths.portable,
            "core started"
        );
        Ok(Self {
            settings,
            facade,
            stop,
            runtime,
            _logs: logs,
        })
    }

    pub fn facade(&self) -> Arc<dyn UiFacade> {
        self.facade.clone()
    }

    /// What the user asked for with this start.
    pub fn hand_off(&self, message: Handoff) {
        self.facade.hand_off(message);
    }

    pub fn shutdown(self) {
        tracing::info!("core stopping");
        self.stop.cancel();
        self.facade.terminals.close_all();
        self.facade.vault.close();
        self.facade.gate.close();
        let grace = Duration::from_secs(self.settings.process.shutdown_grace_s);
        self.runtime.shutdown_timeout(grace);
    }
}

/// Deletes the logs of sessions that ended more than `days` ago.
fn forget_old(sessions: &Path, days: u32) {
    let oldest = Duration::from_secs(u64::from(days) * 24 * 60 * 60);
    for folder in std::fs::read_dir(sessions).into_iter().flatten().flatten() {
        let log = folder.path().join("stream.jsonl");
        let age = std::fs::metadata(log).and_then(|log| log.modified());
        if age.is_ok_and(|at| at.elapsed().is_ok_and(|age| age > oldest))
            && let Err(error) = std::fs::remove_dir_all(folder.path())
        {
            tracing::warn!(%error, "an old session log stays");
        }
    }
}

impl AppFacade {
    fn hand_off(&self, message: Handoff) {
        let show = |what| {
            self.bus.publish(None, Event::AppShow { what });
        };
        match message {
            Handoff::Show => show(ShowWhat::Window),
            Handoff::Quick => show(ShowWhat::Quick),
            Handoff::Open(path) => {
                show(ShowWhat::Window);
                ask(self, LaunchCommand::OpenFolder(path));
            }
        }
    }
}

/// For requests that come from outside the window. A refusal is shown there.
fn ask(facade: &AppFacade, command: LaunchCommand) {
    let reply = facade.send(Command::Launch(command));
    let bus = facade.bus.clone();
    let wait = move || {
        if let Ok(Err(error)) = reply.blocking_recv() {
            tracing::warn!(%error, "request from outside the window refused");
            bus.publish(
                None,
                Event::AppNotice {
                    text: error.to_string(),
                },
            );
        }
    };
    // Opening an app can take seconds, and the next shortcut must not wait for it.
    let started = std::thread::Builder::new()
        .name("crafter-ask".into())
        .stack_size(128 * 1024)
        .spawn(wait);
    if let Err(error) = started {
        tracing::warn!(%error, "nobody waits for the answer");
    }
}
