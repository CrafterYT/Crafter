//! Which orb state shows which presence (GUI spec, section 4.2). Times are in seconds.

use crafter_core::event::{Phase, ThinkingEffort};

use super::states::OrbState;

const WAKE: f64 = 0.7;
const DONE: f64 = 1.8;
const ERROR: f64 = 2.6;
/// While something waits for the user, the orb wakes again this often.
const REMIND: f64 = 4.0;

#[derive(Debug)]
pub struct PresenceTrack {
    phase: Phase,
    effort: ThinkingEffort,
    since: f64,
}

impl Default for PresenceTrack {
    fn default() -> Self {
        Self {
            phase: Phase::Idle,
            effort: ThinkingEffort::Easy,
            since: f64::NEG_INFINITY,
        }
    }
}

impl PresenceTrack {
    /// Returns whether the phase changed.
    pub fn set(&mut self, phase: Phase, effort: ThinkingEffort, now: f64) -> bool {
        let changed = phase != self.phase;
        // A second error or a second "done" starts its beat again.
        if changed || matches!(phase, Phase::Done | Phase::Error) {
            self.since = now;
        }
        self.phase = phase;
        self.effort = effort;
        changed
    }

    pub fn state(&self, now: f64) -> OrbState {
        let age = now - self.since;
        match self.phase {
            Phase::Idle => OrbState::Idle,
            Phase::Typing => OrbState::Listen,
            Phase::Thinking => match self.effort {
                ThinkingEffort::Easy => OrbState::Easy,
                ThinkingEffort::Normal => OrbState::Normal,
                ThinkingEffort::Hard => OrbState::Hard,
            },
            Phase::Working => OrbState::Tool,
            Phase::Speaking => OrbState::Speak,
            Phase::Attention if age % REMIND < WAKE => OrbState::Wake,
            Phase::Done if age < DONE => OrbState::Success,
            Phase::Error if age < ERROR => OrbState::Error,
            Phase::Attention | Phase::Done | Phase::Error => OrbState::Idle,
        }
    }

    /// Seconds since the orb last woke, if it asks for attention.
    pub fn since_wake(&self, now: f64) -> Option<f64> {
        (self.phase == Phase::Attention).then_some((now - self.since) % REMIND)
    }

    /// Seconds since the work was done, if nothing has happened since.
    pub fn since_done(&self, now: f64) -> Option<f64> {
        (self.phase == Phase::Done).then_some(now - self.since)
    }

    /// Like `state`, without the pulse of `Attention`.
    pub fn still_state(&self, now: f64) -> OrbState {
        match self.phase {
            Phase::Attention => OrbState::Wake,
            _ => self.state(now),
        }
    }

    /// Whether `still_state` stays the same until the next presence.
    pub fn is_settled(&self, now: f64) -> bool {
        let age = now - self.since;
        match self.phase {
            Phase::Done => age >= DONE,
            Phase::Error => age >= ERROR,
            _ => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(phase: Phase, effort: ThinkingEffort, age: f64) -> OrbState {
        let mut track = PresenceTrack::default();
        track.set(phase, effort, 100.0);
        track.state(100.0 + age)
    }

    #[test]
    fn every_phase_shows_its_state() {
        use ThinkingEffort::{Easy, Hard, Normal};
        for (phase, effort, age, expected) in [
            (Phase::Idle, Easy, 0.0, OrbState::Idle),
            (Phase::Typing, Easy, 9.0, OrbState::Listen),
            (Phase::Thinking, Easy, 0.0, OrbState::Easy),
            (Phase::Thinking, Normal, 0.0, OrbState::Normal),
            (Phase::Thinking, Hard, 9.0, OrbState::Hard),
            (Phase::Working, Easy, 9.0, OrbState::Tool),
            (Phase::Speaking, Easy, 9.0, OrbState::Speak),
            (Phase::Attention, Easy, 0.5, OrbState::Wake),
            (Phase::Attention, Easy, 1.0, OrbState::Idle),
            (Phase::Attention, Easy, 4.2, OrbState::Wake),
            (Phase::Done, Easy, 1.7, OrbState::Success),
            (Phase::Done, Easy, 1.9, OrbState::Idle),
            (Phase::Error, Easy, 2.5, OrbState::Error),
            (Phase::Error, Easy, 2.7, OrbState::Idle),
        ] {
            assert_eq!(at(phase, effort, age), expected, "{phase:?} after {age} s");
        }
    }

    #[test]
    fn the_still_orb_settles() {
        let mut track = PresenceTrack::default();
        track.set(Phase::Attention, ThinkingEffort::Easy, 0.0);
        assert_eq!(track.still_state(2.0), OrbState::Wake);
        assert!(track.is_settled(2.0));
        track.set(Phase::Done, ThinkingEffort::Easy, 3.0);
        assert!(!track.is_settled(4.0));
        assert!(track.is_settled(5.0));
        assert_eq!(track.still_state(5.0), OrbState::Idle);
    }

    #[test]
    fn a_new_caption_does_not_restart_the_attention_beat() {
        let mut track = PresenceTrack::default();
        assert!(track.set(Phase::Attention, ThinkingEffort::Easy, 0.0));
        assert!(!track.set(Phase::Attention, ThinkingEffort::Easy, 1.0));
        assert_eq!(track.state(1.1), OrbState::Idle);
    }
}
