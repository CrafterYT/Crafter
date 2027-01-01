//! Plays the orb in one window: decides when a frame is due and who draws it.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use crafter_core::event::{Phase, ThinkingEffort};
use slint::{GraphicsAPI, Image, RenderingState, Timer, TimerMode, Window};

use super::governor::{Governor, Step, Tier, frame_rate};
use super::states::OrbState;
use super::tint::Tint;
use super::{Animator, gl};

/// While a still picture waits for the state to end, it looks this often.
const STILL_CHECK: Duration = Duration::from_millis(300);

/// What the window around the orb must do.
pub struct Host {
    /// Shows a picture. With `true` it fades in over the last one.
    pub show: Box<dyn Fn(Image, bool)>,
    pub redraw: Box<dyn Fn()>,
    pub report: Box<dyn Fn(Report)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Report {
    /// The orb is now drawn at this tier.
    Tier(Tier),
    /// `Auto` chose a simpler tier because the last one was too slow.
    Lowered(Tier),
    /// The finest tier this PC manages.
    Measured(Tier),
}

/// How the orb may look.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rules {
    /// `None` lets the governor choose.
    pub tier: Option<Tier>,
    /// The finest tier the governor may choose.
    pub ceiling: Tier,
    /// Time the graphics card first.
    pub measure: bool,
    /// No movement at all.
    pub calm: bool,
    pub tint: Tint,
}

/// Where the orb is now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub visible: bool,
    pub focused: bool,
    /// Width in pixels.
    pub size: u32,
    /// The most frames per second that make sense here.
    pub limit: u32,
}

/// Frames drawn so far, to check the speed.
#[derive(Debug, Default, Clone, Copy)]
pub struct Stats {
    pub frames: u32,
    pub time: Duration,
}

#[allow(clippy::large_enum_variant)] // There is one for each orb.
enum Card {
    /// The window has not been drawn yet.
    Unknown,
    Missing,
    Found {
        gl: Rc<glow::Context>,
        card: gl::Card,
        orb: Option<(usize, gl::Orb)>,
    },
}

struct State {
    animator: Animator,
    rules: Rules,
    place: Place,
    governor: Governor,
    card: Card,
    /// The next time the window is drawn, the orb moves on.
    due: bool,
    last: Option<Instant>,
    /// What the timer runs at.
    rate: u32,
    shown: Option<OrbState>,
    reported: Option<Tier>,
    stats: Stats,
}

pub struct Player {
    host: Host,
    timer: Timer,
    state: RefCell<State>,
}

impl Player {
    /// Nothing moves before `set_rules` and `set_place`.
    pub fn new(window: &Window, host: Host) -> Rc<Self> {
        let rules = Rules {
            tier: None,
            ceiling: Tier::Lite,
            measure: false,
            calm: false,
            tint: Tint::default(),
        };
        let player = Rc::new(Self {
            host,
            timer: Timer::default(),
            state: RefCell::new(State {
                animator: Animator::default(),
                rules,
                place: Place {
                    visible: false,
                    focused: true,
                    size: 0,
                    limit: 60,
                },
                governor: Governor::new(rules.ceiling, rules.measure),
                card: Card::Unknown,
                due: false,
                last: None,
                rate: 0,
                shown: None,
                reported: None,
                stats: Stats::default(),
            }),
        });
        let weak = Rc::downgrade(&player);
        let notified = window.set_rendering_notifier(move |step, api| {
            let Some(player) = weak.upgrade() else { return };
            match step {
                RenderingState::RenderingSetup => player.open_card(api),
                RenderingState::BeforeRendering => player.draw_due(),
                RenderingState::RenderingTeardown => player.close_card(),
                _ => {}
            }
        });
        if notified.is_err() {
            tracing::info!("the window is drawn without a graphics card, and so is the orb");
            player.state.borrow_mut().card = Card::Missing;
        }
        player
    }

    pub fn stats(&self) -> Stats {
        self.state.borrow().stats
    }

    /// The tier the orb is drawn at.
    pub fn tier(&self) -> Tier {
        self.state.borrow().tier()
    }

    pub fn set_rules(self: &Rc<Self>, rules: Rules) {
        let mut state = self.state.borrow_mut();
        if state.rules == rules {
            return;
        }
        if rules.measure && !state.rules.measure {
            state.governor = Governor::new(rules.ceiling, true);
        } else {
            state.governor.set_ceiling(rules.ceiling);
        }
        state.rules = rules;
        state.animator.set_tint(rules.tint);
        drop(state);
        self.restart();
    }

    pub fn set_place(self: &Rc<Self>, place: Place) {
        let old = std::mem::replace(&mut self.state.borrow_mut().place, place);
        // Focus and limit count from the next frame on; only these change what runs.
        if old.visible != place.visible || (old.size != place.size && place.visible) {
            self.restart();
        }
    }

    pub fn set_presence(self: &Rc<Self>, phase: Phase, effort: ThinkingEffort) {
        self.state.borrow_mut().animator.set_presence(phase, effort);
        if self.tier() == Tier::Still {
            self.restart();
        }
    }

    /// Herald wrote this many characters.
    pub fn wrote(&self, characters: usize) {
        self.state.borrow_mut().animator.writing += characters as f32;
    }

    /// The user pressed a key; `quick` is higher for faster typing.
    pub fn typed(&self, quick: f32) {
        let animator = &mut self.state.borrow_mut().animator;
        animator.typing = (animator.typing + quick).min(1.0);
    }

    /// Starts, stops or changes the drawing after anything about it has changed.
    fn restart(self: &Rc<Self>) {
        let mut state = self.state.borrow_mut();
        let tier = state.tier();
        state.last = None;
        state.shown = None;
        state.rate = 0;
        let visible = state.place.visible;
        if !visible {
            state.animator.pause();
        }
        let changed = state.reported.replace(tier) != Some(tier);
        drop(state);
        if changed {
            (self.host.report)(Report::Tier(tier));
        }
        self.timer.stop();
        if visible {
            self.tick();
        }
    }

    /// `restart` for code that runs while the window is being drawn.
    fn restart_soon(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        Timer::single_shot(Duration::ZERO, move || {
            if let Some(player) = weak.upgrade() {
                player.restart();
            }
        });
    }

    fn tick(self: &Rc<Self>) {
        let mut state = self.state.borrow_mut();
        let tier = state.tier();
        if tier == Tier::Still {
            drop(state);
            return self.draw_still();
        }
        let quiet = state.animator.state() == OrbState::Idle;
        let rate = frame_rate(tier, state.place.limit, state.place.focused, quiet).max(1);
        if state.rate != rate {
            state.rate = rate;
            // The first frame at a new speed says nothing about how long frames take.
            state.last = None;
            self.start_timer(Duration::from_secs(1) / rate);
        }
        if tier.grains().is_some() {
            state.due = true;
            drop(state);
            return (self.host.redraw)();
        }
        let started = Instant::now();
        let picture = state.animator.lite_frame();
        let step = state.finish_frame(started);
        drop(state);
        (self.host.show)(picture, false);
        self.follow(step);
    }

    fn start_timer(self: &Rc<Self>, interval: Duration) {
        let weak = Rc::downgrade(self);
        self.timer.start(TimerMode::Repeated, interval, move || {
            if let Some(player) = weak.upgrade() {
                player.tick();
            }
        });
    }

    /// Fades to the picture of the current state, and stops once that state stays.
    fn draw_still(self: &Rc<Self>) {
        let mut state = self.state.borrow_mut();
        let current = state.animator.still_state();
        // The first picture replaces a moving one, which will not exist for much longer.
        let first = state.shown.is_none();
        let picture =
            (state.shown.replace(current) != Some(current)).then(|| state.animator.still(current));
        let settled = state.animator.is_settled();
        drop(state);
        if let Some(picture) = picture {
            (self.host.show)(picture, !first);
        }
        if settled {
            self.timer.stop();
        } else if !self.timer.running() {
            self.start_timer(STILL_CHECK);
        }
    }

    fn open_card(self: &Rc<Self>, api: &GraphicsAPI) {
        let card = match gl::open(api) {
            Ok((gl, card)) => {
                tracing::info!(
                    name = card.name,
                    precise = card.is_precise(),
                    "graphics card"
                );
                Card::Found {
                    gl,
                    card,
                    orb: None,
                }
            }
            Err(reason) => {
                tracing::info!(reason, "the processor draws the orb");
                Card::Missing
            }
        };
        self.state.borrow_mut().card = card;
        self.restart_soon();
    }

    fn close_card(&self) {
        if let Card::Found {
            orb: Some((_, orb)),
            ..
        } = std::mem::replace(&mut self.state.borrow_mut().card, Card::Unknown)
        {
            orb.delete();
        }
    }

    /// Runs just before the window is drawn, with its OpenGL context current.
    fn draw_due(self: &Rc<Self>) {
        let started = Instant::now();
        let mut state = self.state.borrow_mut();
        let grains = state.tier().grains();
        let due = std::mem::take(&mut state.due) && state.place.visible;
        let size = state.place.size.max(16);
        let measuring = state.is_measuring();
        let State { animator, card, .. } = &mut *state;
        let Card::Found { gl, card, orb } = card else {
            return;
        };
        if orb.as_ref().is_some_and(|(old, _)| Some(*old) != grains)
            && let Some((_, old)) = orb.take()
        {
            old.delete();
        }
        let Some(grains) = grains.filter(|_| due) else {
            return;
        };
        let drawn = match orb {
            Some((_, orb)) => orb.draw(size, &animator.gl_frame()),
            None => gl::Orb::new(gl, card, grains).and_then(|new| {
                let (_, orb) = orb.insert((grains, new));
                orb.draw(size, &animator.gl_frame())
            }),
        };
        match drawn {
            Ok(picture) => {
                if measuring {
                    gl::finish(gl);
                }
                let step = state.finish_frame(started);
                drop(state);
                if let Some(picture) = picture {
                    (self.host.show)(picture, false);
                }
                self.follow(step);
            }
            Err(error) => {
                tracing::warn!(error, "the graphics card cannot draw the orb");
                state.card = Card::Missing;
                drop(state);
                self.restart_soon();
            }
        }
    }

    fn follow(self: &Rc<Self>, step: Option<Step>) {
        let Some(step) = step else { return };
        let tier = self.tier();
        tracing::info!(?step, tier = tier.name(), "orb quality");
        match step {
            Step::Simpler { tried: false } => (self.host.report)(Report::Lowered(tier)),
            Step::Measured => (self.host.report)(Report::Measured(tier)),
            Step::Simpler { tried: true } | Step::Finer => {}
        }
        self.restart_soon();
    }
}

impl State {
    fn tier(&self) -> Tier {
        if self.rules.calm {
            return Tier::Still;
        }
        let wanted = self.rules.tier.unwrap_or_else(|| self.governor.tier());
        match &self.card {
            Card::Missing if wanted.grains().is_some() => Tier::Lite,
            Card::Found { card, .. } if !card.is_precise() => wanted.max(Tier::Balanced),
            _ => wanted,
        }
    }

    /// Only the full size on Home shows what the card can do.
    fn is_measuring(&self) -> bool {
        self.rules.tier.is_none() && self.governor.is_measuring() && self.place.limit >= 60
    }

    /// Counts the frame, and lets the governor judge it if it may choose.
    fn finish_frame(&mut self, started: Instant) -> Option<Step> {
        let cost = started.elapsed();
        self.stats.frames += 1;
        self.stats.time += cost;
        let interval = self.last.replace(started).map(|last| started - last)?;
        if self.rules.tier.is_some()
            || self.rules.calm
            || (self.governor.is_measuring() && !self.is_measuring())
        {
            return None;
        }
        let cost = cost.as_secs_f32() * 1000.0;
        self.governor.frame(interval.as_secs_f32(), cost, self.rate)
    }
}
