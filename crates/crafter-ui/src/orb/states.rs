//! The orb's ten states. Each is a set of parameters; the orb eases from one set to the
//! next, so a change of state never jumps. Values are the reference's.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OrbState {
    Idle,
    Wake,
    Listen,
    Easy,
    Normal,
    Hard,
    Tool,
    Speak,
    Success,
    Error,
}

impl OrbState {
    pub const ALL: [Self; 10] = [
        Self::Idle,
        Self::Wake,
        Self::Listen,
        Self::Easy,
        Self::Normal,
        Self::Hard,
        Self::Tool,
        Self::Speak,
        Self::Success,
        Self::Error,
    ];
}

/// Seconds for a parameter to cover about two thirds of the way to its target.
const TIME_CONSTANT: f32 = 0.32;
const COUNT: usize = 16;

/// Names of the parameters by position. The Lite orb uses five of them.
#[derive(Debug, Clone, Copy)]
pub enum Param {
    /// How far the ball unfolds into moving sails.
    Morph,
    /// Rings that turn while tools run.
    Ring,
    Spin,
    /// Speed of the slow kneading.
    Flow,
    /// How many links carry impulses.
    Fire,
    /// Speed of the impulses.
    Pulse,
    Heat,
    /// Sparks thrown out of the core.
    Ember,
    /// Circles that travel outward while the user types.
    Ripple,
    /// Toward the dull wine of an error.
    Glitch,
    Bright,
    /// Light of the centre.
    Core,
    /// Not drawn. Kept so the table matches the reference.
    #[allow(dead_code)]
    Effort,
    /// Amber arms in the core.
    Energy,
    /// Amber light that asks for attention.
    Flush,
    /// Grains drift apart.
    Scatter,
}

#[rustfmt::skip] // One state per line, as in the reference.
const fn target(state: OrbState) -> [f32; COUNT] {
    match state {
        OrbState::Idle => [0.0, 0.0, 0.35, 0.1, 0.1, 0.5, 0.0, 0.0, 0.0, 0.0, 0.85, 0.15, 0.0, 0.05, 0.0, 0.0],
        OrbState::Wake => [0.04, 0.0, 0.7, 0.2, 0.35, 1.0, 0.15, 0.0, 0.3, 0.0, 1.15, 0.45, 0.0, 0.6, 1.0, 0.0],
        OrbState::Listen => [0.08, 0.0, 0.45, 0.2, 0.2, 0.8, 0.05, 0.0, 1.0, 0.0, 1.0, 0.3, 0.0, 0.2, 0.0, 0.12],
        OrbState::Easy => [0.4, 0.0, 0.6, 0.35, 0.25, 1.0, 0.12, 0.0, 0.0, 0.0, 1.0, 0.35, 1.0, 0.3, 0.0, 0.0],
        OrbState::Normal => [0.7, 0.0, 1.0, 0.6, 0.5, 1.6, 0.35, 0.15, 0.0, 0.0, 1.1, 0.5, 2.0, 0.55, 0.0, 0.0],
        OrbState::Hard => [1.0, 0.0, 2.0, 1.1, 0.97, 2.8, 0.95, 1.0, 0.0, 0.0, 1.3, 1.0, 3.0, 0.8, 0.0, 0.0],
        OrbState::Tool => [0.35, 0.9, 1.2, 0.8, 0.45, 2.0, 0.35, 0.0, 0.0, 0.0, 1.1, 0.55, 0.0, 0.45, 0.0, 0.0],
        OrbState::Speak => [0.62, 0.0, 0.8, 0.5, 0.6, 1.6, 0.3, 0.1, 0.0, 0.0, 1.15, 0.6, 0.0, 0.6, 0.0, 0.0],
        OrbState::Success => [0.04, 0.0, 0.6, 0.3, 0.3, 1.0, 0.2, 0.0, 0.0, 0.0, 1.3, 0.7, 0.0, 0.8, 0.6, 0.0],
        OrbState::Error => [0.2, 0.0, 0.2, 0.1, 0.05, 0.3, 0.0, 0.0, 0.0, 1.0, 0.7, 0.1, 0.0, 0.0, 0.0, 1.0],
    }
}

#[derive(Debug, Clone)]
pub struct Params([f32; COUNT]);

impl Params {
    pub fn at(state: OrbState) -> Self {
        Self(target(state))
    }

    /// Moves toward `state` by `seconds`.
    pub fn ease(&mut self, state: OrbState, seconds: f32) {
        let step = 1.0 - (-seconds.clamp(0.0, 0.25) / TIME_CONSTANT).exp();
        for (value, target) in self.0.iter_mut().zip(target(state)) {
            *value += (target - *value) * step;
        }
    }

    pub fn get(&self, param: Param) -> f32 {
        self.0[param as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_covers_two_thirds_in_one_time_constant_and_arrives() {
        let mut params = Params::at(OrbState::Idle);
        for _ in 0..4 {
            params.ease(OrbState::Wake, TIME_CONSTANT / 4.0);
        }
        assert!((params.get(Param::Flush) - 0.632).abs() < 0.01);
        for _ in 0..20 {
            params.ease(OrbState::Wake, 0.25);
        }
        assert!((params.get(Param::Flush) - 1.0).abs() < 0.001);
        assert!((params.get(Param::Bright) - 1.15).abs() < 0.001);
    }
}
