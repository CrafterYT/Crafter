//! The orb. The core says what is happening; this decides how it looks and draws it.

pub mod cpu;
pub mod gl;
pub mod governor;
pub mod player;
pub mod presence;
mod random;
pub mod states;
pub mod tint;
mod web;

use std::time::Instant;

use crafter_core::event::{Phase, ThinkingEffort};
use slint::Image;

use presence::PresenceTrack;
use states::{OrbState, Params};
use tint::Tint;

/// The moment every still picture shows.
const STILL_TIME: f32 = 4.0;

/// What the orb does over time, whoever draws it.
pub struct Animator {
    lite: cpu::Orb,
    params: Params,
    tint: Tint,
    track: PresenceTrack,
    started: Instant,
    last: Option<Instant>,
    /// The state of the last frame and when it began.
    current: (OrbState, f64),
    /// Characters per second Herald is writing, smoothed.
    pub writing: f32,
    /// How fast the user is typing, 0 to 1.
    pub typing: f32,
    stills: [Option<Image>; OrbState::ALL.len()],
}

impl Default for Animator {
    fn default() -> Self {
        Self {
            lite: cpu::Orb::new(),
            params: Params::at(OrbState::Idle),
            tint: Tint::default(),
            track: PresenceTrack::default(),
            started: Instant::now(),
            last: None,
            current: (OrbState::Idle, 0.0),
            writing: 0.0,
            typing: 0.0,
            stills: Default::default(),
        }
    }
}

impl Animator {
    fn now(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    pub fn set_presence(&mut self, phase: Phase, effort: ThinkingEffort) {
        if self.track.set(phase, effort, self.now()) {
            match phase {
                Phase::Thinking => self.lite.fire(14, 6),
                Phase::Idle => self.lite.fire(2, 6),
                _ => self.lite.fire(8, 6),
            }
        }
    }

    pub fn set_tint(&mut self, tint: Tint) {
        if self.tint != tint {
            self.tint = tint;
            self.stills = Default::default();
        }
    }

    pub fn state(&self) -> OrbState {
        self.track.state(self.now())
    }

    /// The still orb does not pulse: it keeps asking for attention until it is answered.
    pub fn still_state(&self) -> OrbState {
        self.track.still_state(self.now())
    }

    /// Whether the still picture stays as it is until the presence changes.
    pub fn is_settled(&self) -> bool {
        self.track.is_settled(self.now())
    }

    /// Forgets the time since the last frame, so the orb does not jump after a pause.
    pub fn pause(&mut self) {
        self.last = None;
    }

    /// Moves on to now. Returns the seconds since the frame before.
    fn step(&mut self) -> (OrbState, f32) {
        let now = Instant::now();
        let step = self
            .last
            .replace(now)
            .map_or(1.0 / 60.0, |last| (now - last).as_secs_f32())
            .min(0.25);
        let state = self.state();
        if state != self.current.0 {
            self.current = (state, self.now());
        }
        self.params.ease(state, step);
        self.typing *= 0.94_f32.powf(step * 60.0);
        self.writing *= 0.97_f32.powf(step * 60.0);
        (state, step)
    }

    /// The next frame, drawn by the processor.
    pub fn lite_frame(&mut self) -> Image {
        let (state, step) = self.step();
        let level = self.level(state);
        let busy = matches!(state, OrbState::Normal | OrbState::Hard | OrbState::Tool);
        self.lite.stir(level, step, busy);
        Image::from_rgba8_premultiplied(self.lite.draw(&cpu::Frame {
            time: self.started.elapsed().as_secs_f32(),
            step,
            params: &self.params,
            level,
            tint: self.tint,
        }))
    }

    /// The next frame, for the graphics card to draw.
    pub fn gl_frame(&mut self) -> gl::Frame {
        let (state, step) = self.step();
        let level = |wanted| {
            if state == wanted {
                self.level(state)
            } else {
                0.0
            }
        };
        let now = self.now();
        gl::Frame {
            time: now,
            step,
            params: self.params.clone(),
            tint: self.tint,
            state_age: (now - self.current.1) as f32,
            speech: level(OrbState::Speak),
            typing: level(OrbState::Listen),
            since_wake: self.track.since_wake(now).map(|since| since as f32),
            since_done: self.track.since_done(now).map(|since| since as f32),
        }
    }

    /// The one picture of a state. Drawn the first time it is needed.
    pub fn still(&mut self, state: OrbState) -> Image {
        let (level, tint) = (self.level(state), self.tint);
        self.stills[state as usize]
            .get_or_insert_with(|| {
                Image::from_rgba8_premultiplied(cpu::Orb::new().draw(&cpu::Frame {
                    time: STILL_TIME,
                    step: 0.0,
                    params: &Params::at(state),
                    level,
                    tint,
                }))
            })
            .clone()
    }

    fn level(&self, state: OrbState) -> f32 {
        let ms = self.now() as f32 * 1000.0;
        match state {
            OrbState::Speak => {
                (0.35 + self.writing / 140.0 + 0.2 * (ms / 90.0).sin() * (ms / 233.0).sin())
                    .clamp(0.0, 1.0)
            }
            OrbState::Listen => self.typing.min(1.0),
            OrbState::Easy | OrbState::Tool => 0.25,
            OrbState::Normal => 0.45,
            OrbState::Hard => 0.65,
            OrbState::Success | OrbState::Wake => 0.5,
            OrbState::Idle | OrbState::Error => 0.05,
        }
    }
}
