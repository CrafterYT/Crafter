//! The small orb on the desktop.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use crafter_core::facade::Command;
use crafter_core::preferences::Preference;
use slint::winit_030::winit::event::WindowEvent;
use slint::winit_030::{EventResult, WinitWindowAccessor};
use slint::{ComponentHandle, PhysicalPosition, PlatformError, Timer, TimerMode};

use super::desktop::{self, Area};
use crate::orb::governor::Tier;
use crate::orb::player::{Host, Place, Player, Rules};
use crate::shell::{Shell, show_picture};
use crate::slint_ui::{FloatingWindow, OrbPicture};

/// How close to an edge the orb must be let go to jump there.
const REACH: f32 = 16.0;
/// Space around the orb where it first appears.
const CORNER: f32 = 16.0;
const FRAMES: u32 = 30;

pub struct Floating {
    window: FloatingWindow,
    orb: Rc<Player>,
    shown: Cell<bool>,
    /// The user has moved it, and it has not found its place yet.
    dragged: Cell<bool>,
    settle: Timer,
}

impl Floating {
    pub fn new(shell: &Rc<Shell>) -> Result<Rc<Self>, PlatformError> {
        let window = FloatingWindow::new()?;
        window.set_size(shell.ui().get_floating_size() as f32);
        let floating = Rc::new(Self {
            orb: Player::new(window.window(), host(&window)),
            window,
            shown: Cell::new(false),
            dragged: Cell::new(false),
            settle: Timer::default(),
        });
        floating.connect(shell);
        floating.set_rules(shell);
        let store = shell.store.borrow();
        floating
            .orb
            .set_presence(store.presence.phase, store.presence.effort);

        // The scale of its own screen is known only once the window exists.
        let scale = shell.window().window().scale_factor();
        floating.put(shell.beside.floating_at.get(), scale);
        floating.window.show()?;
        let weak = Rc::downgrade(&floating);
        let ready = async move {
            let Some(floating) = weak.upgrade() else {
                return;
            };
            match floating.window.window().winit_window().await {
                Ok(window) => {
                    desktop::make_quiet(&window, false);
                    desktop::show_quietly(&window, floating.shown.get());
                    floating.place_orb();
                }
                Err(error) => tracing::error!(%error, "no floating orb"),
            }
        };
        if let Err(error) = slint::spawn_local(ready) {
            tracing::error!(%error, "could not start a window task");
        }
        Ok(floating)
    }

    fn connect(self: &Rc<Self>, shell: &Rc<Shell>) {
        let window = &self.window;
        window.on_open_quick_bar(shell.later(|shell| shell.toggle_quick_bar(true)));
        window.on_open_crafter(shell.later(|shell| shell.show_window()));
        window.on_hide_orb(shell.later(|shell| shell.ui().invoke_set_floating_orb(false)));
        window.on_stop_all(shell.later(Shell::stop_or_resume));
        window.on_exit(shell.later(Shell::exit));
        on!(shell, window.on_pause_journal, |shell, pause| {
            shell.send(Command::PauseJournal(pause));
        });
        on!(shell, window.on_set_private, |shell, on| {
            shell.send(Command::SetPrivateMode(on));
        });
        on!(self, window.on_drag, |floating| {
            floating.dragged.set(true);
            let window = floating.window.window();
            if let Some(Err(error)) = window.with_winit_window(|w| w.drag_window()) {
                tracing::warn!(%error, "the floating orb cannot be moved");
            }
        });
        let (weak, shell) = (Rc::downgrade(self), Rc::downgrade(shell));
        window.window().on_winit_window_event(move |_, event| {
            if let (WindowEvent::Moved(_), Some(floating)) = (event, weak.upgrade())
                && floating.dragged.get()
            {
                let (weak, shell) = (weak.clone(), shell.clone());
                let look = Duration::from_millis(60);
                floating.settle.start(TimerMode::Repeated, look, move || {
                    if let (Some(floating), Some(shell)) = (weak.upgrade(), shell.upgrade())
                        && !desktop::mouse_is_down()
                    {
                        floating.settle.stop();
                        floating.dragged.set(false);
                        floating.settle(&shell);
                    }
                });
            }
            EventResult::Propagate
        });
    }

    /// The user has let go of it.
    fn settle(&self, shell: &Rc<Shell>) {
        let window = self.window.window();
        let (at, scale) = (window.position(), window.scale_factor());
        let size = self.pixels(scale);
        let mut at = [at.x, at.y];
        if let Some(screen) = desktop::screen_of(Area::new(at, size, size)) {
            at = screen.snap(at, size, size, (REACH * scale) as i32);
            window.set_position(PhysicalPosition::new(at[0], at[1]));
        }
        shell.beside.floating_at.set(Some(at));
        shell.prefer(Preference::FloatingAt(at));
    }

    /// Goes to `at` if that is on a screen, and to the corner by the clock otherwise.
    fn put(&self, at: Option<[i32; 2]>, scale: f32) {
        let size = self.pixels(scale);
        let known = at.and_then(|at| {
            let screen = desktop::screen_of(Area::new(at, size, size))?;
            Some(screen.fit(at, size, size, 0))
        });
        let corner = || {
            let screen = desktop::active_screen()?;
            let far = [screen.right, screen.bottom];
            Some(screen.fit(far, size, size, (CORNER * scale) as i32))
        };
        if let Some([x, y]) = known.or_else(corner) {
            self.window
                .window()
                .set_position(PhysicalPosition::new(x, y));
        }
    }

    fn pixels(&self, scale: f32) -> i32 {
        (self.window.get_size() * scale).round() as i32
    }

    pub fn resize(&self, size: i32) {
        self.window.set_size(size as f32);
        let at = self.window.window().position();
        self.put(Some([at.x, at.y]), self.window.window().scale_factor());
        self.place_orb();
    }

    pub fn set_rules(&self, shell: &Shell) {
        let main = shell.orb_rules();
        self.orb.set_rules(Rules {
            tier: main.tier.map(|tier| tier.max(Tier::Balanced)),
            ceiling: main.ceiling.max(Tier::Balanced),
            // The big orb does the measuring.
            measure: false,
            calm: main.calm,
            tint: main.tint,
        });
    }

    fn place_orb(&self) {
        self.orb.set_place(Place {
            visible: self.shown.get(),
            // It never has the focus, so it rests while nothing happens.
            focused: false,
            size: self.pixels(self.window.window().scale_factor()) as u32,
            limit: FRAMES,
        });
    }

    pub fn show(&self, show: bool) {
        if self.shown.replace(show) == show {
            return;
        }
        self.window
            .window()
            .with_winit_window(|window| desktop::show_quietly(window, show));
        self.place_orb();
    }

    pub fn close(&self) {
        self.show(false);
        if let Err(error) = self.window.hide() {
            tracing::warn!(%error, "the floating orb stays");
        }
    }

    pub fn window(&self) -> &FloatingWindow {
        &self.window
    }

    pub fn orb(&self) -> &Rc<Player> {
        &self.orb
    }

    /// Where it is, if it shows.
    pub fn area(&self) -> Option<Area> {
        let window = self.window.window();
        let (at, size) = (window.position(), self.pixels(window.scale_factor()));
        self.shown
            .get()
            .then(|| Area::new([at.x, at.y], size, size))
    }
}

fn host(window: &FloatingWindow) -> Host {
    let shown = window.as_weak();
    let drawn = window.as_weak();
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
        // The settings show the quality of the big orb.
        report: Box::new(|_| {}),
    }
}
