//! One line that opens anywhere.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use crafter_core::event::Target;
use crafter_core::facade::Command;
use crafter_core::ids::MessageId;
use slint::winit_030::winit::event::WindowEvent;
use slint::winit_030::{EventResult, WinitWindowAccessor};
use slint::{ComponentHandle, PhysicalPosition, PlatformError, SharedString, Timer};

use super::desktop::{self, Area};
use crate::shell::Shell;
use crate::slint_ui::QuickBarWindow;
use crate::store::Store;
use crate::view::model;

/// The most results it shows.
const RESULTS: usize = 6;
/// The window is larger than the bar, because the shadow needs space (`quick-bar.slint`).
const MARGIN: f32 = 24.0;
/// The height of the bar with nothing below the line.
const LINE: f32 = 56.0;
const WIDTH: f32 = 560.0 + 2.0 * MARGIN;
/// The height it may grow to. It opens where all of it would fit.
const TALLEST: f32 = 300.0;
/// How long a line from Crafter stays if the user does nothing.
const NOTICE_TIME: Duration = Duration::from_secs(5);

pub struct QuickBar {
    window: QuickBarWindow,
    open: Cell<bool>,
    /// The user can type here. Windows may refuse that to a new window, and losing what it
    /// never had is not the user clicking elsewhere.
    was_in_front: Cell<bool>,
    /// The last message before the user asked Herald something here.
    asked_after: RefCell<Option<Option<MessageId>>>,
    close_soon: Timer,
    /// Its lower edge stays here, so that it grows away from the orb below it.
    bottom: Cell<Option<i32>>,
}

impl QuickBar {
    pub fn new(shell: &Rc<Shell>) -> Result<Rc<Self>, PlatformError> {
        let bar = Rc::new(Self {
            window: QuickBarWindow::new()?,
            open: Cell::new(false),
            was_in_front: Cell::new(false),
            asked_after: RefCell::default(),
            close_soon: Timer::default(),
            bottom: Cell::new(None),
        });
        let window = &bar.window;
        window.on_closed(shell.later(Shell::close_quick_bar));
        window.on_open_chat(shell.later(|shell| {
            shell.close_quick_bar();
            shell.show_window();
            shell.ui().invoke_go("chat".into());
        }));
        let (weak, of) = (Rc::downgrade(&bar), Rc::downgrade(shell));
        window.on_edited(move |text| {
            if let (Some(bar), Some(shell)) = (weak.upgrade(), of.upgrade()) {
                bar.edited(&shell, &text);
            }
        });
        let (weak, of) = (Rc::downgrade(&bar), Rc::downgrade(shell));
        window.on_send(move |text, to| {
            if let (Some(bar), Some(shell)) = (weak.upgrade(), of.upgrade()) {
                bar.send(&shell, text.trim(), &to);
            }
        });
        let of = Rc::downgrade(shell);
        window.on_picked(move |id| {
            if let Some(shell) = of.upgrade() {
                pick(&shell, &id);
            }
        });
        let (weak, of) = (Rc::downgrade(&bar), Rc::downgrade(shell));
        window.window().on_winit_window_event(move |_, event| {
            let Some(bar) = weak.upgrade() else {
                return EventResult::Propagate;
            };
            match event {
                WindowEvent::Focused(true) => {
                    let window = bar.window.window();
                    let in_front = window.with_winit_window(desktop::is_in_front);
                    bar.was_in_front.set(in_front.unwrap_or_default());
                }
                WindowEvent::Focused(false) if bar.is_idle() => {
                    // The window may not disappear while it handles an event.
                    let of = of.clone();
                    Timer::single_shot(Duration::ZERO, move || {
                        if let Some(shell) = of.upgrade() {
                            shell.close_quick_bar();
                        }
                    });
                }
                WindowEvent::Resized(size) => {
                    if let Some(bottom) = bar.bottom.get() {
                        let window = bar.window.window();
                        let (x, y) = (window.position().x, bottom - size.height as i32);
                        window.set_position(PhysicalPosition::new(x, y));
                    }
                }
                _ => {}
            }
            EventResult::Propagate
        });
        Ok(bar)
    }

    /// Nothing would be lost if it closed.
    fn is_idle(&self) -> bool {
        self.is_open()
            && self.was_in_front.get()
            && self.window.invoke_line() == ""
            && self.asked_after.borrow().is_none()
            && self.window.get_notice() == ""
    }

    pub fn is_open(&self) -> bool {
        self.open.get()
    }

    pub fn window(&self) -> &QuickBarWindow {
        &self.window
    }

    /// Opens on the screen the user works on, or beside `anchor`.
    pub fn open(self: &Rc<Self>, anchor: Option<Area>) {
        self.open.set(true);
        self.reset();
        let screen = match anchor {
            Some(anchor) => desktop::screen_of(anchor),
            None => desktop::active_screen(),
        };
        if let Err(error) = self.window.show() {
            tracing::error!(%error, "no quick bar");
            self.open.set(false);
            return;
        }
        let bar = self.clone();
        let ready = async move {
            if let Ok(window) = bar.window.window().winit_window().await {
                desktop::make_quiet(&window, true);
                if let Some(screen) = screen {
                    let scale = window.scale_factor() as f32;
                    let ([x, y], grows_up) = place(screen, anchor, scale);
                    let height = window.outer_size().height as i32;
                    bar.bottom.set(grows_up.then_some(y + height));
                    let at = PhysicalPosition::new(x, y);
                    bar.window.window().set_position(at);
                }
                window.focus_window();
            }
            bar.window.invoke_begin();
        };
        if let Err(error) = slint::spawn_local(ready) {
            tracing::error!(%error, "could not start a window task");
        }
    }

    fn reset(&self) {
        self.close_soon.stop();
        self.bottom.set(None);
        self.was_in_front.set(false);
        self.asked_after.replace(None);
        self.window.set_reply(SharedString::default());
        self.window.set_waiting(false);
        self.window.set_notice(SharedString::default());
        self.window.set_found(model([]));
    }

    pub fn close(&self) {
        if !self.open.replace(false) {
            return;
        }
        self.reset();
        if let Err(error) = self.window.hide() {
            tracing::warn!(%error, "the quick bar stays");
        }
    }

    /// Says something, and closes again if the user did not come here to type.
    pub fn notice(self: &Rc<Self>, text: &str) {
        let only_notice = self.window.invoke_line() == "";
        self.window.set_notice(text.into());
        if only_notice {
            let weak = Rc::downgrade(self);
            self.close_soon
                .start(slint::TimerMode::SingleShot, NOTICE_TIME, move || {
                    if let Some(bar) = weak.upgrade() {
                        bar.window.invoke_closed();
                    }
                });
        }
    }

    fn edited(&self, shell: &Shell, text: &str) {
        self.close_soon.stop();
        self.window.set_notice(SharedString::default());
        let found = if text.trim().is_empty() {
            Vec::new()
        } else {
            shell.find(text, RESULTS)
        };
        // Enter runs a command, but a sentence goes to Herald even if a page is named in it.
        let chosen = if text.starts_with('/') && !found.is_empty() {
            0
        } else {
            -1
        };
        self.window.set_found(model(found));
        self.window.set_current(chosen);
    }

    fn send(self: &Rc<Self>, shell: &Rc<Shell>, text: &str, to: &str) {
        if text.is_empty() {
            return;
        }
        if text.starts_with('/') && to != "inbox" {
            return pick(shell, text);
        }
        self.window.set_found(model([]));
        let (command, done) = match to {
            "inbox" => (
                Command::RunCommand(format!("/inbox {text}")),
                "Saved to your inbox.",
            ),
            "hive" => (
                Command::SendMessage {
                    text: text.into(),
                    target: Target::Hive,
                },
                "The hive has it.",
            ),
            _ => {
                let last = shell.store.borrow().last_message();
                self.asked_after.replace(Some(last));
                self.window.set_reply(SharedString::default());
                self.window.set_waiting(true);
                (
                    Command::SendMessage {
                        text: text.into(),
                        target: Target::Herald,
                    },
                    "",
                )
            }
        };
        let bar = self.clone();
        shell.send_then(command, move |_, result| {
            if result.is_err() {
                // What the user typed stays, for another try.
                bar.asked_after.replace(None);
                bar.window.set_waiting(false);
                return;
            }
            bar.window.invoke_begin();
            if !done.is_empty() {
                bar.notice(done);
            }
        });
    }

    /// Shows what Herald has answered so far.
    pub fn show_reply(&self, store: &Store) {
        if let Some(after) = &*self.asked_after.borrow() {
            let reply = store.herald_after(after.as_ref());
            self.window.set_reply(crate::markdown::plain(reply).into());
        }
    }
}

/// Runs a result of the list, or a command as typed.
fn pick(shell: &Rc<Shell>, id: &str) {
    shell.close_quick_bar();
    // Commands and pages show what they do in the main window.
    if !shell.is_launch(id) {
        shell.show_window();
    }
    shell.run_found(id);
}

/// Where the window goes, and whether it grows upwards from there.
fn place(screen: Area, anchor: Option<Area>, scale: f32) -> ([i32; 2], bool) {
    let pixels = |length: f32| (length * scale) as i32;
    let (width, tallest, margin) = (pixels(WIDTH), pixels(TALLEST), pixels(MARGIN));
    let Some(orb) = anchor else {
        let x = (screen.left + screen.right - width) / 2;
        let y = screen.top + (screen.bottom - screen.top) * 22 / 100;
        return (screen.fit([x, y], width, tallest, 0), false);
    };
    let height = pixels(LINE) + 2 * margin;
    let above = orb.top - screen.top > tallest;
    let y = if above { orb.top - height } else { orb.bottom };
    // Its shadow may reach beyond the screen, the bar itself not.
    let at = screen.fit([orb.right - width + margin, y], width, height, -margin);
    (at, above)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_opens_on_the_side_of_the_orb_with_space() {
        let screen = Area::new([0, 0], 1920, 1080);
        let low = Area::new([1816, 976], 88, 88);
        assert_eq!(place(screen, Some(low), 1.0), ([1320, 872], true));
        let high = Area::new([0, 0], 88, 88);
        assert_eq!(place(screen, Some(high), 1.0), ([-24, 88], false));
        assert_eq!(place(screen, None, 1.0), ([656, 237], false));
    }
}
