//! The windows beside the main one: the floating orb, the quick bar and the tray icon
//! (GUI spec, section 8).

pub mod desktop;
mod floating;
pub mod keys;
mod quick_bar;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use crafter_core::facade::Command;
use crafter_core::launch::LaunchCommand;
use crafter_core::preferences::Preference;
use slint::winit_030::WinitWindowAccessor;
use slint::{ComponentHandle, Timer, TimerMode};

use crate::orb::player::Player;
use crate::shell::{Pending, Shell};
use crate::slint_ui::{Theme, Tone, Tray, TrayItem, Ui};
use crate::store::text;
use crate::view::model;
use desktop::Situation;
use floating::Floating;
use quick_bar::QuickBar;

/// How often Crafter looks at what Windows does not report by itself.
const LOOK_AROUND: Duration = Duration::from_secs(1);
/// A menu longer than this is hard to use.
const TRAY_ITEMS: usize = 15;

#[derive(Default)]
pub struct Beside {
    floating: RefCell<Option<Rc<Floating>>>,
    pub quick_bar: RefCell<Option<Rc<QuickBar>>>,
    tray: RefCell<Option<Tray>>,
    pub situation: Cell<Situation>,
    /// Other windows hide all of the main window.
    pub covered: Cell<bool>,
    look_around: Timer,
    pub tray_explained: Cell<bool>,
    pub floating_at: Cell<Option<[i32; 2]>>,
}

impl Shell {
    pub fn start_looking_around(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.look_around();
        self.beside
            .look_around
            .start(TimerMode::Repeated, LOOK_AROUND, move || {
                if let Some(shell) = weak.upgrade() {
                    shell.look_around();
                }
            });
    }

    fn look_around(self: &Rc<Self>) {
        let now = desktop::situation();
        if self.beside.situation.replace(now) != now {
            tracing::info!(?now, "the PC is used differently");
            self.set_orb_rules();
            self.place_floating();
        }
        let window = self.window().window();
        let covered = self.is_visible()
            && window
                .with_winit_window(desktop::is_covered)
                .unwrap_or_default();
        if self.beside.covered.replace(covered) != covered {
            self.place_orb();
        }
    }

    /// Creates, shows, hides or removes the floating orb, whatever is right now.
    pub fn place_floating(self: &Rc<Self>) {
        let ui = self.ui();
        if !ui.get_floating_orb() {
            if let Some(old) = self.beside.floating.take() {
                old.close();
                self.leave_if_nothing_is_left();
            }
            return;
        }
        let in_front = ui.get_floating_hides() && self.is_visible() && self.focused.get();
        let show = !in_front && !self.beside.situation.get().full_screen;
        let known = self.beside.floating.borrow().clone();
        let floating = match known {
            Some(floating) => floating,
            None if show => match Floating::new(self) {
                Ok(new) => {
                    self.beside.floating.replace(Some(new.clone()));
                    new
                }
                Err(error) => {
                    tracing::error!(%error, "no floating orb");
                    ui.set_floating_orb(false);
                    return;
                }
            },
            None => return,
        };
        floating.show(show);
        self.follow();
    }

    /// The small windows show the same state as the main one.
    pub fn follow(self: &Rc<Self>) {
        let main = self.ui();
        let theme = self.window().global::<Theme>();
        let same = |ui: Ui, look: Theme| {
            ui.set_caption(main.get_caption());
            ui.set_phase_tone(main.get_phase_tone());
            ui.set_halted(main.get_halted());
            ui.set_private(main.get_private());
            ui.set_waiting(main.get_waiting());
            look.set_dark(theme.get_dark());
            look.set_reduced_motion(theme.get_reduced_motion());
            look.set_accent(theme.get_accent());
        };
        let store = self.store.borrow();
        let paused = store.journal.get("paused").and_then(|p| p.as_bool());
        if let Some(floating) = &*self.beside.floating.borrow() {
            let window = floating.window();
            same(window.global(), window.global());
            window.set_journal_known(paused.is_some());
            window.set_journal_paused(paused == Some(true));
        }
        if let Some(bar) = &*self.beside.quick_bar.borrow() {
            same(bar.window().global(), bar.window().global());
            bar.show_reply(&store);
        }
        if let Some(tray) = &*self.beside.tray.borrow() {
            same(tray.global(), tray.global());
            tray.set_journal_known(paused.is_some());
            tray.set_journal_paused(paused == Some(true));
        }
    }

    /// Everything that draws an orb.
    pub fn for_orbs(&self, change: impl Fn(&Rc<Player>)) {
        change(&self.orb);
        if let Some(floating) = &*self.beside.floating.borrow() {
            change(floating.orb());
        }
    }

    pub fn resize_floating(&self, size: i32) {
        if let Some(floating) = &*self.beside.floating.borrow() {
            floating.resize(size);
        }
    }

    pub fn floating_rules(self: &Rc<Self>) {
        let floating = self.beside.floating.borrow().clone();
        if let Some(floating) = floating {
            floating.set_rules(self);
        }
    }

    /// Opens the quick bar, or closes it if it is open. `beside` puts it next to the floating orb.
    pub fn toggle_quick_bar(self: &Rc<Self>, beside: bool) {
        let bar = match self.quick_bar() {
            Some(bar) => bar,
            None => return,
        };
        if bar.is_open() {
            return self.close_quick_bar();
        }
        let floating = self.beside.floating.borrow().clone();
        let anchor = floating.filter(|_| beside).and_then(|f| f.area());
        bar.open(anchor);
        self.follow();
    }

    fn quick_bar(self: &Rc<Self>) -> Option<Rc<QuickBar>> {
        if let Some(bar) = &*self.beside.quick_bar.borrow() {
            return Some(bar.clone());
        }
        match QuickBar::new(self) {
            Ok(new) => {
                self.beside.quick_bar.replace(Some(new.clone()));
                Some(new)
            }
            Err(error) => {
                tracing::error!(%error, "no quick bar");
                None
            }
        }
    }

    fn quick_bar_is_open(&self) -> bool {
        let bar = self.beside.quick_bar.borrow();
        bar.as_ref().is_some_and(|bar| bar.is_open())
    }

    pub fn close_quick_bar(self: &Rc<Self>) {
        if let Some(bar) = &*self.beside.quick_bar.borrow() {
            bar.close();
        }
        self.leave_if_nothing_is_left();
    }

    /// Tells the user something where they can see it.
    pub fn say(self: &Rc<Self>, text: &str, tone: Tone) {
        if self.is_visible() && !self.quick_bar_is_open() {
            return self.toast(text, tone);
        }
        if let Some(bar) = self.quick_bar() {
            if !bar.is_open() {
                bar.open(None);
            }
            bar.notice(text);
            self.follow();
        }
    }

    /// Started with Windows: the icon is the only way in, whatever the settings say, and
    /// closing the window leads back to it. Nothing is saved.
    pub fn live_in_tray(&self) {
        let ui = self.ui();
        ui.set_tray(true);
        ui.set_keep_running(true);
    }

    pub fn has_tray(&self) -> bool {
        self.beside.tray.borrow().is_some()
    }

    /// Shows or removes the tray icon, as the settings say.
    pub fn place_tray(self: &Rc<Self>) {
        if !self.ui().get_tray() {
            if let Some(tray) = self.beside.tray.take()
                && let Err(error) = tray.hide()
            {
                tracing::warn!(%error, "the tray icon stays");
            }
            return;
        }
        if self.beside.tray.borrow().is_none() {
            match self.new_tray() {
                Ok(tray) => drop(self.beside.tray.replace(Some(tray))),
                Err(error) => {
                    tracing::error!(%error, "no tray icon");
                    self.ui().set_tray(false);
                }
            }
        }
        self.show_tray_items();
        self.follow();
    }

    pub fn show_tray_items(&self) {
        if let Some(tray) = &*self.beside.tray.borrow() {
            let store = self.store.borrow();
            let items = store.launch.iter().take(TRAY_ITEMS);
            tray.set_launch(model(items.map(|item| TrayItem {
                id: text(item, "id").into(),
                name: text(item, "name").into(),
            })));
        }
    }

    fn new_tray(self: &Rc<Self>) -> Result<Tray, slint::PlatformError> {
        let tray = Tray::new()?;
        tray.on_open_crafter(self.later(|shell| shell.show_window()));
        tray.on_open_waiting(self.later(|shell| {
            shell.show_window();
            shell.ui().invoke_open_waiting("".into());
        }));
        tray.on_open_quick_bar(self.later(|shell| shell.toggle_quick_bar(false)));
        tray.on_stop_all(self.later(Self::stop_or_resume));
        tray.on_exit(self.later(Self::exit));
        on!(self, tray.on_pause_journal, |shell, pause| {
            shell.send(Command::PauseJournal(pause));
        });
        on!(self, tray.on_set_private, |shell, on| {
            shell.send(Command::SetPrivateMode(on));
        });
        on!(self, tray.on_run, |shell, id| {
            shell.run_item(&id);
        });
        tray.show()?;
        Ok(tray)
    }

    /// A callback without arguments that does not keep the shell alive.
    pub fn later(self: &Rc<Self>, act: impl Fn(&Rc<Self>) + 'static) -> impl Fn() + 'static {
        let weak = Rc::downgrade(self);
        move || {
            if let Some(shell) = weak.upgrade() {
                act(&shell);
            }
        }
    }

    /// Stopping asks first; the question is in the main window.
    fn stop_or_resume(self: &Rc<Self>) {
        if self.ui().get_halted() {
            return self.send(Command::Resume);
        }
        self.show_window();
        self.ask_user(Pending::StopAll);
    }

    /// The main window's close button.
    pub fn close_window(self: &Rc<Self>) {
        let ui = self.ui();
        if ui.get_keep_running() {
            self.hide_window();
            if !self.beside.tray_explained.replace(true) {
                self.prefer(Preference::TrayExplained);
                self.say(
                    "Crafter keeps running. Its icon is beside the clock.",
                    Tone::None,
                );
            }
        } else if ui.get_run_active() {
            self.ask_user(Pending::Exit);
        } else {
            self.exit();
        }
    }

    pub fn exit(self: &Rc<Self>) {
        if self.ui().get_run_active() {
            self.send(Command::Halt);
        }
        if let Err(error) = slint::quit_event_loop() {
            tracing::error!(%error, "Crafter cannot end");
        }
    }

    /// Crafter must not go on without any way to reach it.
    fn leave_if_nothing_is_left(self: &Rc<Self>) {
        let ui = self.ui();
        if !self.is_open() && !self.quick_bar_is_open() && !ui.get_tray() && !ui.get_floating_orb()
        {
            self.exit();
        }
    }

    pub fn open_folder(self: &Rc<Self>, path: String) {
        self.send_then(
            Command::Launch(LaunchCommand::OpenFolder(path)),
            |shell, done| {
                if done.is_ok() {
                    let text = "This is the project folder now. It stays locked: opening a folder gives nobody permission.";
                    shell.say(text, Tone::Green);
                }
            },
        );
    }
}
