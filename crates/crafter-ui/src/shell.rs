//! Runs the window: passes clicks to the core, core events to the store, and drives the orb.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crafter_core::bus::{RecvError, Subscription};
use crafter_core::event::{Phase, ShowWhat, Target, Zone};
use crafter_core::facade::{ApprovalDecision, Command, Control, UiFacade};
use crafter_core::ids::{AgentId, MessageId};
use crafter_core::launch::LaunchCommand;
use crafter_core::model::EffortLevel;
use crafter_core::preferences::{Accent, OrbTier, Preference, ThemeChoice, UiPreferences};
use crafter_core::zones::ZonedPath;
use slint::winit_030::winit::event::WindowEvent;
use slint::winit_030::{EventResult, WinitWindowAccessor};
use slint::{
    CloseRequestResponse, ComponentHandle, Global, Image, Model, ModelRc, PhysicalPosition, Timer,
    TimerMode, VecModel,
};
use tokio::sync::oneshot;

use crate::UiOptions;
use crate::launch;
use crate::orb::governor::Tier;
use crate::orb::player::{Host, Place, Player, Report, Rules, Stats as OrbStats};
use crate::orb::tint::Tint;
use crate::slint_ui::{
    Found, MainWindow, OrbPicture, OrbPlace, Question, SettingsSection, Term, TextRow, Theme,
    Toast, Tone, Ui,
};
use crate::store::{Dirty, Store, text};
use crate::terminal::TerminalPage;
use crate::vault::VaultPage;
use crate::view::{self, View};
use crate::windows::Beside;
use crate::windows::desktop::{self, Area};
use crate::zones::ZonesPage;

const TOAST_TIME: Duration = Duration::from_secs(3);
const MAX_TOASTS: usize = 3;
/// The orb is never drawn larger than this many pixels, only stretched.
const MAX_ORB: f32 = 1040.0;
/// How long after the last key the user still counts as typing.
const TYPING_TIME: Duration = Duration::from_millis(1200);

/// Page id, title and icon.
const PAGES: [(&str, &str, &str); 13] = [
    ("home", "Home", "home"),
    ("chat", "Chat", "chat"),
    ("hive", "Hive", "hive"),
    ("inbox", "Inbox", "inbox"),
    ("you", "You", "you"),
    ("playbooks", "Playbooks", "book"),
    ("schedule", "Schedule", "cal"),
    ("journal", "Journal", "journal"),
    ("vault", "Vault", "db"),
    ("zones", "Zones", "shield"),
    ("launch", "Launch", "rocket"),
    ("agents", "Other agents", "agents"),
    ("settings", "Settings", "gear"),
];

/// Instant commands (build spec, section 7.3).
const COMMANDS: [(&str, &str); 19] = [
    ("/status", "Show what every agent is doing"),
    ("/brief", "Show today's brief"),
    ("/play", "Start a playbook"),
    ("/remind", "Set a reminder"),
    ("/note", "Keep a thought in your notes"),
    ("/open", "Open a note"),
    ("/hive", "Give the hive a task"),
    ("/agent", "Give another agent a task, such as codex"),
    (
        "/ask",
        "Write a prompt into ChatGPT or Claude, such as /ask chatgpt draw a cat",
    ),
    (
        "/hand",
        "Let the Hand do something in an app or the browser",
    ),
    ("/theme", "Dark, light, or a colour such as /theme gold"),
    ("/orb", "Set the orb quality, such as /orb lite"),
    ("/pause", "Pause the hive"),
    ("/resume", "Resume the hive"),
    ("/stop", "Stop every agent"),
    ("/private", "Private mode on or off"),
    ("/journal", "Open today's journal"),
    ("/launch", "Open the Launch page"),
    ("/help", "Show what you can do"),
];

/// Said to Herald, these ask for the same as `/stop`.
const STOPS: [&str; 2] = ["stop everything", "stop all"];

/// Settings sections in the order of the GUI specification, with a line for those that a
/// later phase fills.
const SETTINGS: [(&str, &str, &str); 19] = [
    ("appearance", "Appearance", ""),
    ("models", "Models and effort", ""),
    ("herald", "Assistant", ""),
    ("route", "Model route", ""),
    ("claude", "Claude Code", ""),
    ("keybinds", "Keybinds", ""),
    ("folders", "Folders and Windows", ""),
    (
        "vault",
        "Vault",
        "Your vault folder and its index. No vault is connected yet.",
    ),
    (
        "zones",
        "Zones",
        "Import and export of zone rules. Without rules, every folder is locked.",
    ),
    ("connections", "Connections", ""),
    ("pc", "PC and browser", ""),
    ("schedule", "Schedule and budget", ""),
    ("journal", "Journal", ""),
    ("performance", "Performance", ""),
    ("background", "Background", ""),
    ("extensions", "Claude extensions", ""),
    (
        "screen",
        "Screen agent",
        "Later: an agent that can see the screen. Nothing of it exists yet.",
    ),
    ("logs", "Logs and diagnostics", ""),
    ("about", "About", ""),
];

/// What the window has done so far, to check its speed.
#[derive(Debug, Default, Clone, Copy)]
pub struct Stats {
    pub batches: u32,
    pub batch_time: Duration,
    pub slowest_batch: Duration,
}

/// What happens when the user says yes to the question on the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pending {
    /// Requests leave for OmniRoute.
    Gateway,
    StopAll,
    Exit,
    /// A Launch command that asks before it runs.
    Run(String),
    /// More freedom for agents in a place with much or something secret in it.
    Zone(ZonedPath, Zone),
    /// A project folder that no rule covers.
    Project(String),
    /// Text for the shell in front, and how many lines it has.
    Paste(String, usize),
    /// A terminal tab in which something is running.
    CloseTab(String),
    /// A row of Settings that asks first: its id, the value, and the question.
    Row(String, String, String),
}

pub struct Shell {
    window: MainWindow,
    pub(crate) facade: Arc<dyn UiFacade>,
    pub(crate) vault: VaultPage,
    pub(crate) zones: ZonesPage,
    pub(crate) terminal: TerminalPage,
    pub(crate) store: RefCell<Store>,
    view: RefCell<View>,
    pub(crate) orb: Rc<Player>,
    /// The small windows.
    pub(crate) beside: Beside,
    pending: RefCell<Option<Pending>>,
    wanted_tier: Cell<OrbTier>,
    measured_tier: Cell<OrbTier>,
    /// The finest tier for this device profile.
    profile_tier: Tier,
    typing_timer: Timer,
    typing: Cell<bool>,
    last_key: Cell<Option<Instant>>,
    toasts: Rc<VecModel<Toast>>,
    /// What the user has written into the form of a playbook.
    play_values: RefCell<HashMap<String, String>>,
    next_toast: Cell<i32>,
    /// The main window is open, though perhaps minimised.
    open: Cell<bool>,
    minimized: Cell<bool>,
    pub(crate) focused: Cell<bool>,
    /// Position and size when the window was last neither minimised nor maximised.
    normal: Cell<Option<([i32; 2], [u32; 2])>>,
    batch_interval: Duration,
    stats: Cell<Stats>,
}

impl Shell {
    pub fn new(
        facade: Arc<dyn UiFacade>,
        options: &UiOptions,
    ) -> Result<Rc<Self>, slint::PlatformError> {
        let preferences = &options.preferences;
        let window = MainWindow::new()?;
        let profile_tier = Tier::from_choice(options.orb_ceiling).unwrap_or(Tier::Lite);
        let shell = Rc::new_cyclic(|weak: &Weak<Self>| Self {
            view: RefCell::new(View::new(&window)),
            // The rules and the place follow in `start`.
            orb: Player::new(window.window(), orb_host(&window, weak)),
            window,
            facade,
            store: RefCell::default(),
            vault: VaultPage::default(),
            zones: ZonesPage::default(),
            terminal: TerminalPage::default(),
            beside: Beside::default(),
            pending: RefCell::default(),
            wanted_tier: Cell::new(preferences.orb_tier),
            measured_tier: Cell::new(preferences.orb_measured),
            profile_tier,
            typing_timer: Timer::default(),
            typing: Cell::new(false),
            last_key: Cell::new(None),
            toasts: Rc::default(),
            play_values: RefCell::default(),
            next_toast: Cell::new(0),
            open: Cell::new(false),
            minimized: Cell::new(false),
            focused: Cell::new(false),
            normal: Cell::new(None),
            batch_interval: Duration::from_secs(1) / options.batches_per_second.max(1),
            stats: Cell::default(),
        });
        shell.start(options);
        Ok(shell)
    }

    fn start(self: &Rc<Self>, options: &UiOptions) {
        let preferences = &options.preferences;
        let ui = self.window.global::<Ui>();
        ui.set_version(options.version.into());
        ui.set_toasts(self.toasts.clone().into());
        ui.set_settings_sections(view::model(SETTINGS.map(|(id, label, text)| {
            SettingsSection {
                id: id.into(),
                label: label.into(),
                text: text.into(),
            }
        })));
        ui.set_theme_choice(preferences.theme.id().into());
        ui.set_sidebar_open(preferences.sidebar_open);
        ui.set_orb_behind(f32::from(preferences.orb_behind));
        ui.set_orb_tier(preferences.orb_tier.id().into());
        let theme = self.window.global::<Theme>();
        theme.set_reduced_motion(preferences.reduced_motion);
        theme.set_accent(preferences.accent.id().into());
        self.window
            .set_restored_width(preferences.window_width as f32);
        self.window
            .set_restored_height(preferences.window_height as f32);
        ui.set_floating_orb(preferences.floating_orb);
        ui.set_floating_size(preferences.floating_size as i32);
        ui.set_floating_hides(preferences.floating_hides);
        ui.set_tray(preferences.tray || preferences.keep_running);
        ui.set_keep_running(preferences.keep_running);
        self.beside.tray_explained.set(preferences.tray_explained);
        self.beside.floating_at.set(spot(&preferences.floating_at));
        self.connect(&ui);
        self.connect_launch(&ui);
        self.connect_vault(&ui);
        self.connect_zones(&ui);
        self.connect_sheet(&ui);
        self.connect_terminal(preferences.chat_terminal);
        self.connect_background(&ui);
        self.watch_window(preferences);
        self.set_orb_rules();
        self.refresh();
        self.go("home");

        let events = self.facade.subscribe();
        self.send(Command::LoadState);
        let shell = Rc::downgrade(self);
        self.spawn(listen(shell, events));
    }

    pub fn window(&self) -> &MainWindow {
        &self.window
    }

    pub fn stats(&self) -> (Stats, OrbStats) {
        (self.stats.get(), self.orb.stats())
    }

    pub(crate) fn spawn(&self, future: impl Future<Output = ()> + 'static) {
        if let Err(error) = slint::spawn_local(future) {
            tracing::error!(%error, "could not start a window task");
        }
    }

    fn connect(self: &Rc<Self>, ui: &Ui) {
        on!(self, ui.on_go, |shell, page| shell.go(&page));
        on!(self, ui.on_send, |shell, text, target| shell
            .submit(&text, &target));
        on!(self, ui.on_decide, |shell, id, decision| shell
            .decide(&id, &decision));
        on!(self, ui.on_challenge, |shell, id, text| shell.send(
            Command::ChallengeRequest {
                id: MessageId::from(id.as_str()),
                text: text.into(),
            }
        ));
        on!(self, ui.on_act, |shell, id, action| shell.send(
            Command::CardAction {
                id: MessageId::from(id.as_str()),
                action: action.into(),
            }
        ));
        on!(self, ui.on_add_fact, |shell, section, text| {
            let (section, text) = (section.into(), text.into());
            shell.send(Command::AddFact { section, text });
        });
        on!(self, ui.on_prepare_play, |shell, id| shell
            .prepare_play(&id));
        on!(self, ui.on_set_param, |shell, name, value| {
            let mut values = shell.play_values.borrow_mut();
            values.insert(name.into(), value.into());
        });
        on!(self, ui.on_play, |shell, id| {
            let values = shell.play_values.borrow().clone().into_iter().collect();
            let playbook = id.into();
            shell.send_then(Command::Play { playbook, values }, |shell, done| {
                if done.is_ok() {
                    shell.prepare_play("");
                    shell.go("chat");
                }
            });
        });
        on!(self, ui.on_remind, |shell, text| {
            let command = Command::RunCommand(format!("/remind {text}"));
            shell.send_then(command, |shell, done| {
                if done.is_ok() {
                    shell.say("The reminder is set.", Tone::Green);
                }
            });
        });
        on!(self, ui.on_add_job, |shell, ask, at, days| {
            let days = days.split(',').filter(|day| !day.is_empty());
            let days = days.map(str::to_owned).collect();
            let (ask, at) = (ask.into(), at.into());
            shell.send_then(Command::AddJob { ask, at, days }, |shell, done| {
                if done.is_ok() {
                    shell.say("Added to the schedule.", Tone::Green);
                }
            });
        });
        on!(self, ui.on_pause_journal, |shell, on| shell
            .send(Command::PauseJournal(on)));
        on!(self, ui.on_toggle_run, |shell, id| {
            shell.store.borrow_mut().toggle(&id);
            shell.refresh();
        });
        on!(self, ui.on_open_waiting, |shell, _id| shell.go("chat"));
        on!(self, ui.on_set_target, |shell, target| {
            shell.ui().set_target(target);
            view::show_model(&shell.ui(), &shell.store.borrow());
        });
        on!(self, ui.on_typing, |shell, text| shell.typed(&text));
        on!(self, ui.on_set_model, |shell, model| shell.send(
            Command::SetDefaultModel {
                target: shell.target(),
                model: model.into(),
            }
        ));
        on!(self, ui.on_set_effort, |shell, label| {
            let level = EffortLevel::ALL
                .into_iter()
                .find(|level| label == level.label());
            if let Some(effort) = level {
                let target = shell.target();
                shell.send(Command::SetDefaultEffort { target, effort });
            }
        });
        on!(self, ui.on_filter_files, |shell| shell
            .view
            .borrow()
            .show_files(&shell.ui(), &shell.store.borrow()));
        on!(self, ui.on_ask_to_stop, |shell| shell
            .ask_user(Pending::StopAll));
        on!(self, ui.on_confirmed, |shell| shell.confirmed());
        // Slint is in the middle of its own work here.
        on!(self, ui.on_theme_changed, |shell| {
            Timer::single_shot(Duration::ZERO, shell.later(Shell::follow));
        });
        on!(self, ui.on_control_agent, |shell, id, action| {
            let control = match action.as_str() {
                "pause" => Control::Pause,
                "resume" => Control::Resume,
                _ => Control::Stop,
            };
            let agent = AgentId(id.into());
            shell.send(Command::AgentControl { agent, control });
        });
        on!(self, ui.on_set_agent_model, |shell, id, model| {
            let command = Command::SetAgentModel {
                agent: AgentId(id.into()),
                model: Some(model.to_string()).filter(|model| !model.is_empty()),
            };
            shell.send_then(command, |shell, done| {
                if done.is_ok() {
                    shell.say("It counts from its next task on.", Tone::None);
                }
            });
        });
        on!(self, ui.on_check_model, |shell, model| {
            shell.say("Asking the model…", Tone::None);
            let model = Some(model.to_string()).filter(|model| !model.is_empty());
            shell.send_then(Command::CheckModel(model), |shell, done| {
                if done.is_ok() {
                    shell.say("It answers.", Tone::Green);
                }
            });
        });
        on!(self, ui.on_set_route, |shell, route| {
            if route == "omniroute" {
                shell.ask_user(Pending::Gateway);
            } else {
                shell.send(Command::SetGateway(false));
            }
        });
        on!(self, ui.on_resume, |shell| shell.send(Command::Resume));
        on!(self, ui.on_search, |shell, text| shell.search(&text));
        on!(self, ui.on_run_found, |shell, id| shell.run_found(&id));
        on!(self, ui.on_toggle_theme, |shell| {
            let dark = shell.window.global::<Theme>().get_dark();
            shell.set_theme(if dark { "light" } else { "dark" });
        });
        on!(self, ui.on_set_theme, |shell, theme| shell
            .set_theme(&theme));
        on!(self, ui.on_set_accent, |shell, accent| shell
            .set_theme(&accent));
        on!(self, ui.on_toggle_sidebar, |shell| {
            let open = !shell.ui().get_sidebar_open();
            shell.ui().set_sidebar_open(open);
            shell.prefer(Preference::SidebarOpen(open));
        });
        on!(self, ui.on_set_orb_tier, |shell, tier| shell
            .set_orb_tier(&tier));
        on!(self, ui.on_set_orb_behind, |shell, percent| {
            let percent = percent.round().clamp(0.0, 30.0) as u8;
            shell.prefer(Preference::OrbBehind(percent));
        });
        on!(self, ui.on_set_reduced_motion, |shell, on| {
            shell.window.global::<Theme>().set_reduced_motion(on);
            shell.prefer(Preference::ReducedMotion(on));
            shell.set_orb_rules();
        });
        on!(self, ui.on_window_changed, |shell, minimized| {
            shell.minimized.set(minimized);
            shell.place_orb();
            shell.show_terminal();
        });
        on!(self, ui.on_orb_resized, |shell| shell.place_orb());
        on!(self, ui.on_notify, |shell, text| shell
            .toast(&text, Tone::None));
    }

    /// Follows what Slint does not report itself.
    fn watch_window(self: &Rc<Self>, preferences: &UiPreferences) {
        let window = self.window.window();
        let size = [preferences.window_width, preferences.window_height];
        if let Some(at) = spot(&preferences.window_at) {
            let area = Area::new(at, size[0] as i32, size[1] as i32);
            if let Some(screen) = desktop::screen_of(area) {
                let [x, y] = screen.fit(at, size[0] as i32, 0, 0);
                window.set_position(PhysicalPosition::new(x, y));
            }
        }
        let weak = Rc::downgrade(self);
        window.on_winit_window_event(move |window, event| {
            if let Some(shell) = weak.upgrade() {
                shell.window_event(window, event);
            }
            EventResult::Propagate
        });
        let weak = Rc::downgrade(self);
        window.on_close_requested(move || {
            if let Some(shell) = weak.upgrade() {
                shell.close_window();
            }
            // `close_window` hides it if it should go.
            CloseRequestResponse::KeepWindowShown
        });
    }

    fn window_event(self: &Rc<Self>, window: &slint::Window, event: &WindowEvent) {
        match event {
            WindowEvent::Focused(focused) => {
                self.focused.set(*focused);
                self.place_orb();
                // Showing another window from here would confuse both.
                Timer::single_shot(Duration::ZERO, self.later(Self::place_floating));
            }
            WindowEvent::Moved(_) | WindowEvent::Resized(_) => self.remember_place(window),
            WindowEvent::DroppedFile(path) => {
                self.open_folder(path.to_string_lossy().into_owned());
            }
            _ => {}
        }
    }

    fn remember_place(&self, window: &slint::Window) {
        if window.is_minimized() || window.is_maximized() {
            return;
        }
        let (at, size) = (window.position(), window.size());
        let size = size.to_logical(window.scale_factor());
        // Windows parks minimised windows far outside, sometimes before it says so.
        if at.x > -30_000 && size.width > 0.0 {
            let size = [size.width as u32, size.height as u32];
            self.normal.set(Some(([at.x, at.y], size)));
        }
    }

    /// Where the window opens the next time.
    pub fn place(&self) -> Option<Preference> {
        self.normal
            .get()
            .map(|(at, [width, height])| Preference::Window {
                width,
                height,
                maximized: self.window.window().is_maximized(),
                at,
            })
    }

    /// Shows the main window and brings it to the front.
    pub(crate) fn show_window(self: &Rc<Self>) {
        if let Err(error) = self.window.show() {
            tracing::error!(%error, "the window does not open");
            return;
        }
        self.open.set(true);
        self.window.window().set_minimized(false);
        self.place_orb();
        self.show_terminal();
        let weak = Rc::downgrade(self);
        self.spawn(async move {
            let Some(shell) = weak.upgrade() else { return };
            if let Ok(window) = shell.window.window().winit_window().await {
                window.focus_window();
            }
        });
    }

    pub(crate) fn hide_window(self: &Rc<Self>) {
        if let Err(error) = self.window.hide() {
            tracing::warn!(%error, "the window stays");
        }
        self.open.set(false);
        self.focused.set(false);
        self.place_orb();
        self.show_terminal();
        self.place_floating();
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open.get()
    }

    pub(crate) fn is_visible(&self) -> bool {
        self.open.get() && !self.minimized.get()
    }

    /// Puts a question on the screen and remembers what a yes means.
    pub(crate) fn ask_user(&self, about: Pending) {
        let (title, body, confirm, danger) = match &about {
            Pending::StopAll => (
                "Stop every agent?".into(),
                "All running agents stop where they are and nothing new starts. Files already written stay as they are. You can still talk in the chat. Your own terminal tabs keep running. You can resume at any time.".into(),
                "Stop all",
                true,
            ),
            Pending::Exit => (
                "Stop the run and exit?".into(),
                "Agents are still working. They stop where they are, and files already written stay as they are.".into(),
                "Stop and exit",
                true,
            ),
            Pending::Zone(place, zone) => {
                let may = match zone {
                    Zone::Green => "Green means agents can read, edit and run anything",
                    _ => "Yellow means agents may read, and change things when you say yes,",
                };
                let secrets = match place.secrets {
                    true => " Files in it look like keys or passwords.",
                    false => "",
                };
                (
                    "Unlock this whole area?".into(),
                    slint::format!("{may} inside {}.{secrets}", place.path),
                    match zone {
                        Zone::Green => "Make it green",
                        _ => "Make it yellow",
                    },
                    true,
                )
            }
            Pending::Project(path) => (
                "Let agents work in this folder?".into(),
                slint::format!("{path} is not in your zones yet, so it is locked. Open it as yellow and agents must ask before every change. You can change this later in Zones."),
                "Open as yellow",
                false,
            ),
            Pending::Paste(text, lines) => (
                slint::format!("Paste {lines} lines?"),
                slint::format!("The shell may run them at once. They start with: {}", text.trim_start().chars().take(80).collect::<String>()),
                "Paste",
                false,
            ),
            Pending::Gateway => (
                "Send requests to OmniRoute?".into(),
                "Your prompts, code, files and notes then go to whichever provider OmniRoute picks. Anthropic does not support this, so some things may break.".into(),
                "Use OmniRoute",
                true,
            ),
            Pending::Row(_, _, question) => ("Are you sure?".into(), question.into(), "Go on", false),
            Pending::CloseTab(_) => (
                "Close this tab?".into(),
                "Something is still running in it. Closing the tab ends it.".into(),
                "Close",
                true,
            ),
            Pending::Run(id) => {
                let store = self.store.borrow();
                let item = store.launch_item(id);
                let field = |name| item.map_or("", |item| text(item, name));
                (
                    slint::format!("Run {}?", field("name")),
                    field("target").into(),
                    "Run",
                    false,
                )
            }
        };
        self.pending.replace(Some(about));
        let ui = self.ui();
        ui.set_question(Question {
            title,
            body,
            confirm: confirm.into(),
            danger,
        });
        ui.set_confirm_open(true);
    }

    fn confirmed(self: &Rc<Self>) {
        match self.pending.take() {
            Some(Pending::StopAll) => self.send(Command::Halt),
            Some(Pending::Gateway) => self.send(Command::SetGateway(true)),
            Some(Pending::Exit) => self.exit(),
            Some(Pending::Zone(place, zone)) => self.set_zone(place.path, zone),
            Some(Pending::Project(path)) => self.set_zone(path, Zone::Yellow),
            Some(Pending::Paste(text, _)) => self.paste(&text),
            Some(Pending::Row(id, value, _)) => self.do_row(&id, &value),
            Some(Pending::CloseTab(id)) => self.close_tab(&id),
            Some(Pending::Run(id)) => self.send(Command::Launch(LaunchCommand::Run(id))),
            None => {}
        }
    }

    fn connect_background(self: &Rc<Self>, ui: &Ui) {
        on!(self, ui.on_set_floating_orb, |shell, on| {
            shell.ui().set_floating_orb(on);
            shell.prefer(Preference::FloatingOrb(on));
            Timer::single_shot(Duration::ZERO, shell.later(Self::place_floating));
        });
        on!(self, ui.on_set_floating_size, |shell, size| {
            shell.ui().set_floating_size(size);
            shell.prefer(Preference::FloatingSize(size.unsigned_abs()));
            shell.resize_floating(size);
        });
        on!(self, ui.on_set_floating_hides, |shell, on| {
            shell.ui().set_floating_hides(on);
            shell.prefer(Preference::FloatingHides(on));
            shell.place_floating();
        });
        on!(self, ui.on_set_tray, |shell, on| {
            let ui = shell.ui();
            ui.set_tray(on);
            shell.prefer(Preference::Tray(on));
            // Without the icon there would be no way back to a closed window.
            if !on && ui.get_keep_running() {
                ui.invoke_set_keep_running(false);
            }
            shell.place_tray();
        });
        on!(self, ui.on_set_keep_running, |shell, on| {
            let ui = shell.ui();
            ui.set_keep_running(on);
            shell.prefer(Preference::KeepRunning(on));
            if on && !ui.get_tray() {
                ui.invoke_set_tray(true);
            }
        });
    }

    pub(crate) fn ui(&self) -> Ui<'_> {
        self.window.global::<Ui>()
    }

    fn target(&self) -> Target {
        target(&self.ui().get_target())
    }

    /// Sends a command and shows a refusal. Results arrive as events.
    /// Opens the form of a playbook. Without an id it closes.
    fn prepare_play(&self, id: &str) {
        self.play_values.borrow_mut().clear();
        let store = self.store.borrow();
        let playbook = store.playbooks.iter().find(|item| text(item, "id") == id);
        let params = playbook.and_then(|item| item.get("params")?.as_array());
        let rows = params.into_iter().flatten().map(|param| TextRow {
            id: param["name"].as_str().unwrap_or_default().into(),
            text: param["name"].as_str().unwrap_or_default().into(),
            note: param["about"].as_str().unwrap_or_default().into(),
            tone: Tone::None,
        });
        let ui = self.ui();
        ui.set_play_params(ModelRc::new(rows.collect::<VecModel<_>>()));
        ui.set_play_id(id.into());
    }

    pub(crate) fn send(self: &Rc<Self>, command: Command) {
        self.send_then(command, |_, _| {});
    }

    /// The same, and does something with the answer.
    pub(crate) fn send_then(
        self: &Rc<Self>,
        command: Command,
        then: impl FnOnce(&Rc<Self>, &crafter_core::Result<()>) + 'static,
    ) {
        let reply = self.facade.send(command);
        let weak = Rc::downgrade(self);
        self.spawn(async move {
            if let Ok(done) = reply.await
                && let Some(shell) = weak.upgrade()
            {
                then(&shell, &done);
                if let Err(error) = done {
                    shell.say(&error.to_string(), Tone::Red);
                }
            }
        });
    }

    pub(crate) fn prefer(self: &Rc<Self>, preference: Preference) {
        self.send(Command::SetPreference(preference));
    }

    pub fn toast(self: &Rc<Self>, text: &str, tone: Tone) {
        let id = self.next_toast.get();
        self.next_toast.set(id.wrapping_add(1));
        if self.toasts.row_count() == MAX_TOASTS {
            self.toasts.remove(0);
        }
        self.toasts.push(Toast {
            id,
            text: text.into(),
            tone,
        });
        let toasts = self.toasts.clone();
        Timer::single_shot(TOAST_TIME, move || {
            if let Some(index) = toasts.iter().position(|toast| toast.id == id) {
                toasts.remove(index);
            }
        });
    }

    pub(crate) fn go(self: &Rc<Self>, page: &str) {
        let Some((id, title, ..)) = PAGES.iter().find(|(id, ..)| *id == page) else {
            return;
        };
        let ui = self.ui();
        ui.set_recording("".into());
        ui.set_page((*id).into());
        ui.set_page_title((*title).into());
        ui.set_orb_place(match *id {
            "home" => OrbPlace::Home,
            "chat" if !Term::get(&self.window).get_open() => OrbPlace::Behind,
            _ => OrbPlace::Gone,
        });
        let stats = self.orb.stats();
        if *id == "settings" && stats.frames > 0 {
            let average = stats.time.as_secs_f32() * 1000.0 / stats.frames as f32;
            ui.set_orb_frame_time(slint::format!("{average:.1} ms"));
        }
        if *id == "zones" {
            self.show_zones();
        }
        if *id == "vault" {
            self.show_vault();
        }
        // Windows' animation switch may have changed since.
        self.set_orb_rules();
        self.place_orb();
        self.show_terminal();
    }

    fn submit(self: &Rc<Self>, text: &str, to: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        self.typed("");
        if text.starts_with('/') {
            return self.command(text);
        }
        if to == "herald" && STOPS.contains(&text.trim_end_matches('.').to_lowercase().as_str()) {
            return self.ask_user(Pending::StopAll);
        }
        self.go("chat");
        self.send(Command::SendMessage {
            text: text.into(),
            target: target(to),
        });
    }

    /// `/commands` about the interface act here; the core answers all others.
    fn command(self: &Rc<Self>, text: &str) {
        let (name, rest) = text.split_once(' ').unwrap_or((text, ""));
        match (name, rest.trim()) {
            ("/theme", "") => self.ui().invoke_toggle_theme(),
            ("/theme", theme) => self.set_theme(theme),
            ("/orb", tier) => self.set_orb_tier(tier),
            ("/journal", _) => self.go("journal"),
            ("/launch", _) => self.go("launch"),
            ("/stop", _) => self.ask_user(Pending::StopAll),
            ("/resume", _) => self.send(Command::Resume),
            _ => {
                self.go("chat");
                self.send(Command::RunCommand(text.into()));
            }
        }
    }

    fn decide(self: &Rc<Self>, id: &str, decision: &str) {
        let decision = match decision {
            "approve-once" => ApprovalDecision::ApproveOnce,
            "allow-run" => ApprovalDecision::AllowForRun,
            "always" => ApprovalDecision::AlwaysAllow,
            "grant-timed" => ApprovalDecision::GrantReadOnly,
            "grant-once" => ApprovalDecision::GrantOnce,
            // Anything unknown must not open a door.
            _ => ApprovalDecision::Deny,
        };
        self.send(Command::DecideApproval {
            id: id.into(),
            decision,
        });
    }

    fn set_theme(self: &Rc<Self>, name: &str) {
        if let Some(accent) = Accent::ALL.into_iter().find(|one| one.id() == name) {
            self.window.global::<Theme>().set_accent(name.into());
            self.set_orb_rules();
            return self.prefer(Preference::Accent(accent));
        }
        let Some(theme) = ThemeChoice::ALL.into_iter().find(|t| t.id() == name) else {
            let colours = Accent::ALL.map(Accent::id).join(", ");
            let text = format!("Themes: dark, light, system. Colours: {colours}.");
            return self.toast(&text, Tone::Red);
        };
        self.ui().set_theme_choice(name.into());
        self.prefer(Preference::Theme(theme));
    }

    fn set_orb_tier(self: &Rc<Self>, name: &str) {
        let Some(tier) = OrbTier::ALL.into_iter().find(|t| t.id() == name) else {
            return self.toast(
                "Orb quality: auto, ultra, high, balanced, lite or still.",
                Tone::Red,
            );
        };
        self.wanted_tier.set(tier);
        self.ui().set_orb_tier(name.into());
        self.prefer(Preference::OrbTier(tier));
        // Choosing Auto measures again, in case the PC was busy the first time.
        if tier == OrbTier::Auto {
            self.measured_tier.set(tier);
        }
        self.set_orb_rules();
    }

    fn search(&self, text: &str) {
        self.ui().set_found(view::model(self.find(text, 9)));
    }

    /// Pages, Launch items and commands that fit the text.
    pub(crate) fn find(&self, query: &str, limit: usize) -> Vec<Found> {
        let query = query.trim().to_lowercase();
        let is_command = query.starts_with('/');
        let store = self.store.borrow();
        let pages = PAGES
            .iter()
            .filter(|(_, title, _)| !is_command && title.to_lowercase().contains(&query));
        let pages = pages.map(|(id, title, icon)| Found {
            id: (*id).into(),
            icon: (*icon).into(),
            label: (*title).into(),
            note: store
                .keybind(id)
                .map_or("", |bind| text(bind, "keys"))
                .into(),
        });
        let items = store.launch.iter().filter(|item| {
            !is_command && !query.is_empty() && text(item, "name").to_lowercase().contains(&query)
        });
        let items = items.map(|item| Found {
            id: text(item, "id").into(),
            icon: launch::icon(text(item, "kind")).into(),
            label: text(item, "name").into(),
            note: match text(item, "keys") {
                "" => "Launch".into(),
                keys => keys.into(),
            },
        });
        // Everything after the first word belongs to the command.
        let name = query.split(' ').next().unwrap_or_default();
        let commands = COMMANDS.iter().filter(|(id, note)| match is_command {
            true => id.starts_with(name),
            false => !query.is_empty() && note.to_lowercase().contains(&query),
        });
        let commands = commands.map(found_command);
        items.chain(pages).chain(commands).take(limit).collect()
    }

    pub(crate) fn run_found(self: &Rc<Self>, id: &str) {
        self.ui().set_palette_open(false);
        if id.starts_with('/') {
            self.command(id);
        } else if self.is_launch(id) {
            self.run_item(id);
        } else {
            self.go(id);
        }
    }

    /// Shows the command menu, and the orb listens while the user types.
    fn typed(self: &Rc<Self>, text: &str) {
        let is_command = text.starts_with('/') && !text.contains(char::is_whitespace);
        let commands = COMMANDS
            .iter()
            .filter(|(id, _)| is_command && id.starts_with(text));
        self.ui()
            .set_slash(view::model(commands.map(found_command)));

        let was_typing = self.typing.replace(!text.is_empty());
        if text.is_empty() {
            self.typing_timer.stop();
        } else {
            let now = Instant::now();
            let gap = self.last_key.replace(Some(now)).map(|last| now - last);
            let quick = gap.map_or(0.3, |gap| 0.15 / gap.as_secs_f32().max(0.15));
            self.for_orbs(|orb| orb.typed(quick));
            let weak = Rc::downgrade(self);
            self.typing_timer
                .start(TimerMode::SingleShot, TYPING_TIME, move || {
                    if let Some(shell) = weak.upgrade() {
                        shell.typing.set(false);
                        shell.show_presence();
                    }
                });
        }
        if was_typing != self.typing.get() {
            self.show_presence();
        }
    }

    /// The orb shows the core's presence; typing shows only while nothing else happens.
    fn show_presence(self: &Rc<Self>) {
        let (phase, effort) = {
            let store = self.store.borrow();
            (store.presence.phase, store.presence.effort)
        };
        let quiet = matches!(phase, Phase::Idle | Phase::Done);
        let phase = if quiet && self.typing.get() {
            Phase::Typing
        } else {
            phase
        };
        self.for_orbs(|orb| orb.set_presence(phase, effort));
    }

    fn refresh(self: &Rc<Self>) {
        let mut store = self.store.borrow_mut();
        let dirty = store.take_dirty();
        let written = std::mem::take(&mut store.written);
        let notices = store.take_notices();
        let unlisted = store.unlisted.take();
        let to_open = store.take_to_open();
        let asked_to_show = store.take_asked_to_show();
        drop(store);
        self.for_orbs(|orb| orb.wrote(written));
        self.view
            .borrow_mut()
            .refresh(&self.window, &self.store.borrow(), dirty);
        if dirty.status {
            self.show_presence();
        }
        if dirty.chat {
            self.show_waiting_bar();
        }
        if dirty.launch {
            self.show_tray_items();
        }
        if dirty.zones {
            self.show_zones();
        }
        if dirty.vault {
            self.show_vault();
        }
        if dirty != Dirty::default() {
            self.follow();
        }
        match asked_to_show {
            Some(ShowWhat::Window) => self.show_window(),
            Some(ShowWhat::Quick) => self.toggle_quick_bar(false),
            None => {}
        }
        if let Some(path) = unlisted {
            self.ask_user(Pending::Project(path));
        }
        if let Some(note) = to_open {
            self.go("vault");
            self.open_note(&note);
        }
        for notice in notices {
            self.say(&notice, Tone::None);
        }
    }

    /// Tells the orbs what they may do, after a setting or the PC's situation has changed.
    pub(crate) fn set_orb_rules(self: &Rc<Self>) {
        self.orb.set_rules(self.orb_rules());
        self.floating_rules();
    }

    pub(crate) fn orb_rules(&self) -> Rules {
        let measured = Tier::from_choice(self.measured_tier.get());
        let now = self.beside.situation.get();
        let mut tier = Tier::from_choice(self.wanted_tier.get());
        let mut ceiling = self.profile_tier.max(measured.unwrap_or(self.profile_tier));
        if now.on_battery {
            ceiling = ceiling.simpler();
        }
        if now.remote {
            // Every frame would travel through the network.
            tier = tier.map(|tier| tier.max(Tier::Lite));
            ceiling = ceiling.max(Tier::Lite);
        }
        Rules {
            tier,
            ceiling,
            measure: measured.is_none() && !now.on_battery && !now.remote,
            calm: self.window.global::<Theme>().get_reduced_motion() || self.windows_is_calm(),
            tint: Tint::of(self.window.global::<Theme>().get_cherry()),
        }
    }

    /// Tells the orb where it is, after the page or the window has changed.
    pub(crate) fn place_orb(&self) {
        let ui = self.ui();
        let place = ui.get_orb_place();
        let behind = place == OrbPlace::Behind;
        // Behind the chat it is faint, so half the pixels and frames are enough.
        let detail = if behind { 0.5 } else { 1.0 };
        self.orb.set_place(Place {
            visible: self.is_visible() && !self.beside.covered.get() && place != OrbPlace::Gone,
            focused: self.focused.get(),
            size: (ui.get_orb_size() * detail).min(MAX_ORB).round() as u32,
            limit: if behind { 30 } else { 60 },
        });
    }

    fn orb_reported(self: &Rc<Self>, report: Report) {
        match report {
            Report::Tier(tier) => self.ui().set_orb_actual(tier.name().into()),
            Report::Lowered(tier) => {
                let name = tier.name();
                let text = format!("Orb quality lowered to {name} to keep things smooth.");
                self.toast(&text, Tone::None);
            }
            Report::Measured(tier) => {
                self.measured_tier.set(tier.choice());
                self.prefer(Preference::OrbMeasured(tier.choice()));
                self.set_orb_rules();
            }
        }
    }

    /// Whether Windows asks for no animations. Slint skips them then, so an hour-long
    /// one is over at once.
    fn windows_is_calm(&self) -> bool {
        self.window.invoke_probe_motion()
    }
}

/// Connects the orb to the pictures in the main window.
fn orb_host(window: &MainWindow, shell: &Weak<Shell>) -> Host {
    let shown = window.as_weak();
    let drawn = window.as_weak();
    let shell = shell.clone();
    Host {
        show: Box::new(move |picture, fade| {
            if let Some(window) = shown.upgrade() {
                show_picture(&window.global::<OrbPicture>(), picture, fade);
            }
        }),
        redraw: Box::new(move || {
            if let Some(window) = drawn.upgrade() {
                window.window().request_redraw();
            }
        }),
        report: Box::new(move |report| {
            if let Some(shell) = shell.upgrade() {
                shell.orb_reported(report);
            }
        }),
    }
}

/// Two pictures lie on each other, so that one can fade into the next.
pub(crate) fn show_picture(place: &OrbPicture, picture: Image, fade: bool) {
    let front = place.get_front() != fade;
    if front {
        place.set_picture(picture);
    } else {
        place.set_back(picture);
    }
    place.set_front(front);
}

/// Applies events in batches, at most `ui_event_hz` times a second. The first event after
/// a quiet moment shows at once.
async fn listen(shell: Weak<Shell>, mut events: Subscription) {
    loop {
        let mut next = Some(events.recv().await);
        let started = Instant::now();
        let Some(shell) = shell.upgrade() else { return };
        while let Some(event) = next {
            match event {
                Ok(envelope) => {
                    shell.store.borrow_mut().apply(&envelope);
                    shell.terminal_event(&envelope.event);
                }
                Err(RecvError::Lagged) => shell.send(Command::LoadState),
                Err(RecvError::Closed) => return,
            }
            next = events.try_recv();
        }
        shell.refresh();
        let spent = started.elapsed();
        let mut stats = shell.stats.get();
        stats.batches += 1;
        stats.batch_time += spent;
        stats.slowest_batch = stats.slowest_batch.max(spent);
        shell.stats.set(stats);
        let pause = shell.batch_interval;
        drop(shell);
        sleep(pause.saturating_sub(spent)).await;
    }
}

pub async fn sleep(time: Duration) {
    let (done, wait) = oneshot::channel();
    Timer::single_shot(time, move || {
        // Nobody waits any more once the window has closed.
        let _ = done.send(());
    });
    let _ = wait.await;
}

fn found_command((id, note): &(&str, &str)) -> Found {
    Found {
        id: (*id).into(),
        icon: "right".into(),
        label: (*id).into(),
        note: (*note).into(),
    }
}

fn target(name: &str) -> Target {
    if name == "hive" {
        Target::Hive
    } else {
        Target::Herald
    }
}

/// Two numbers of the settings file.
fn spot(numbers: &[i32]) -> Option<[i32; 2]> {
    numbers.try_into().ok()
}
