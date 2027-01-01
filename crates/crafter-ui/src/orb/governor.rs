//! How fine and how fast the orb is drawn (build spec, section 32.3).

use crafter_core::preferences::OrbTier;

/// From the finest to the simplest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    Ultra,
    High,
    Balanced,
    /// Drawn by the processor.
    Lite,
    /// One picture per state.
    Still,
}

impl Tier {
    /// `None` for `Auto`.
    pub fn from_choice(choice: OrbTier) -> Option<Self> {
        match choice {
            OrbTier::Auto => None,
            OrbTier::Ultra => Some(Self::Ultra),
            OrbTier::High => Some(Self::High),
            OrbTier::Balanced => Some(Self::Balanced),
            OrbTier::Lite => Some(Self::Lite),
            OrbTier::Still => Some(Self::Still),
        }
    }

    pub fn choice(self) -> OrbTier {
        match self {
            Self::Ultra => OrbTier::Ultra,
            Self::High => OrbTier::High,
            Self::Balanced => OrbTier::Balanced,
            Self::Lite => OrbTier::Lite,
            Self::Still => OrbTier::Still,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Ultra => "Ultra",
            Self::High => "High",
            Self::Balanced => "Balanced",
            Self::Lite => "Lite",
            Self::Still => "Still",
        }
    }

    /// How many grains the graphics card draws. `None` if it draws nothing.
    pub fn grains(self) -> Option<usize> {
        match self {
            Self::Ultra => Some(60_000),
            Self::High => Some(30_000),
            Self::Balanced => Some(12_000),
            Self::Lite | Self::Still => None,
        }
    }

    /// Frames per second when nothing holds it back.
    pub fn frame_rate(self) -> u32 {
        match self {
            Self::Ultra | Self::High => 60,
            Self::Balanced => 30,
            Self::Lite => 24,
            Self::Still => 0,
        }
    }

    /// Milliseconds one frame may cost the graphics card (GUI spec, section 15).
    fn cost_limit(self) -> f32 {
        if self == Self::Balanced { 8.0 } else { 6.0 }
    }

    /// One tier down. Lite is the last that moves; only the user chooses Still.
    pub fn simpler(self) -> Self {
        match self {
            Self::Ultra => Self::High,
            Self::High => Self::Balanced,
            Self::Balanced | Self::Lite => Self::Lite,
            Self::Still => Self::Still,
        }
    }

    fn finer(self) -> Self {
        match self {
            Self::Ultra | Self::High => Self::Ultra,
            Self::Balanced => Self::High,
            Self::Lite => Self::Balanced,
            Self::Still => Self::Still,
        }
    }
}

/// Frames per second in this moment.
pub fn frame_rate(tier: Tier, limit: u32, focused: bool, quiet: bool) -> u32 {
    let rate = tier.frame_rate().min(limit);
    if quiet && !focused {
        rate.min(10)
    } else {
        rate
    }
}

/// Seconds the orb must be too slow before it gets simpler.
const PATIENCE: f32 = 3.0;
/// Seconds without trouble before a finer tier gets a try.
const HEADROOM: f32 = 60.0;
/// The longest wait after tries that failed.
const MAX_HEADROOM: f32 = 960.0;
/// Seconds the first measurement of a tier takes.
const MEASURE: f32 = 3.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// This tier was too much. `tried` if it was only a try, which the user need not hear about.
    Simpler {
        tried: bool,
    },
    Finer,
    /// The measurement of this PC is over; this is the finest tier it manages.
    Measured,
}

/// Picks the tier while the choice is `Auto`.
#[derive(Debug)]
pub struct Governor {
    ceiling: Tier,
    tier: Tier,
    average: Option<f32>,
    slow: f32,
    good: f32,
    headroom: f32,
    trying: bool,
    measuring: Option<Measurement>,
}

#[derive(Debug, Default)]
struct Measurement {
    seconds: f32,
    cost: f32,
    frames: u32,
}

impl Governor {
    /// With `measure`, the tiers from `ceiling` down are timed first.
    pub fn new(ceiling: Tier, measure: bool) -> Self {
        Self {
            ceiling,
            tier: ceiling,
            average: None,
            slow: 0.0,
            good: 0.0,
            headroom: HEADROOM,
            trying: false,
            measuring: (measure && ceiling.grains().is_some()).then(Measurement::default),
        }
    }

    pub fn tier(&self) -> Tier {
        self.tier
    }

    /// While this is on, frames must wait for the graphics card, to see the real cost.
    pub fn is_measuring(&self) -> bool {
        self.measuring.is_some()
    }

    /// A finer tier is not possible any more, for example on battery.
    pub fn set_ceiling(&mut self, ceiling: Tier) {
        if ceiling != self.ceiling {
            self.ceiling = ceiling;
            self.change(ceiling);
        }
    }

    fn change(&mut self, tier: Tier) {
        self.tier = tier;
        self.average = None;
        self.slow = 0.0;
        self.good = 0.0;
    }

    /// After every frame: seconds since the frame before, milliseconds this one took, and
    /// how many are wanted per second.
    pub fn frame(&mut self, interval: f32, cost: f32, rate: u32) -> Option<Step> {
        if let Some(measuring) = &mut self.measuring {
            measuring.seconds += interval;
            measuring.cost += cost;
            measuring.frames += 1;
            if measuring.seconds < MEASURE {
                return None;
            }
            let cost = measuring.cost / measuring.frames as f32;
            tracing::info!(tier = self.tier.name(), cost, "orb measured");
            if cost > self.tier.cost_limit() {
                self.change(self.tier.simpler());
                if self.tier.grains().is_some() {
                    self.measuring = Some(Measurement::default());
                    return Some(Step::Simpler { tried: true });
                }
            }
            self.measuring = None;
            self.ceiling = self.tier;
            return Some(Step::Measured);
        }
        let budget = 1.0 / rate.max(1) as f32;
        // Half of the average is about ten frames old.
        let average = self
            .average
            .map_or(interval, |old| old * 0.93 + interval * 0.07);
        self.average = Some(average);
        if average > budget * 1.5 || cost > budget * 800.0 {
            self.slow += interval;
            self.good = 0.0;
        } else {
            self.good += interval;
            self.slow = 0.0;
        }
        if self.slow > PATIENCE && self.tier.simpler() != self.tier {
            let tried = std::mem::take(&mut self.trying);
            if tried {
                self.headroom = (self.headroom * 2.0).min(MAX_HEADROOM);
            }
            self.change(self.tier.simpler());
            return Some(Step::Simpler { tried });
        }
        if self.good > HEADROOM && self.trying {
            // The try went well.
            self.trying = false;
            self.headroom = HEADROOM;
        }
        if self.good > self.headroom && self.tier > self.ceiling {
            self.trying = true;
            self.change(self.tier.finer());
            return Some(Step::Finer);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs frames of `interval` seconds until something changes, for at most `seconds`.
    fn run(governor: &mut Governor, interval: f32, rate: u32, seconds: f32) -> Option<(f32, Step)> {
        let mut at = 0.0;
        while at < seconds {
            at += interval;
            if let Some(step) = governor.frame(interval, 1.0, rate) {
                return Some((at, step));
            }
        }
        None
    }

    #[test]
    fn a_slow_orb_gets_simpler_after_three_seconds_and_comes_back_after_a_minute() {
        let mut governor = Governor::new(Tier::High, false);
        assert_eq!(run(&mut governor, 1.0 / 60.0, 60, 120.0), None);
        let (after, step) = run(&mut governor, 0.05, 60, 10.0).unwrap();
        assert_eq!(step, Step::Simpler { tried: false });
        assert!((3.0..4.5).contains(&after), "{after}");
        assert_eq!(governor.tier(), Tier::Balanced);
        let (after, step) = run(&mut governor, 1.0 / 30.0, 30, 90.0).unwrap();
        assert_eq!(step, Step::Finer);
        assert!((60.0..61.0).contains(&after), "{after}");
        assert_eq!(governor.tier(), Tier::High);
    }

    #[test]
    fn it_never_goes_above_its_ceiling_or_below_lite() {
        let mut governor = Governor::new(Tier::Balanced, false);
        assert_eq!(run(&mut governor, 1.0 / 30.0, 30, 200.0), None);
        for expected in [Tier::Lite, Tier::Lite] {
            run(&mut governor, 0.2, 30, 10.0);
            assert_eq!(governor.tier(), expected);
        }
    }

    #[test]
    fn a_failed_try_waits_longer_before_the_next_one() {
        let mut governor = Governor::new(Tier::Balanced, false);
        run(&mut governor, 0.2, 30, 10.0);
        run(&mut governor, 1.0 / 24.0, 24, 70.0);
        assert_eq!(governor.tier(), Tier::Balanced);
        let (_, step) = run(&mut governor, 0.2, 30, 10.0).unwrap();
        assert_eq!(step, Step::Simpler { tried: true });
        let (after, step) = run(&mut governor, 1.0 / 24.0, 24, 200.0).unwrap();
        assert_eq!(step, Step::Finer);
        assert!(after > 119.0, "{after}");
    }

    #[test]
    fn measuring_finds_the_finest_tier_the_card_manages() {
        let mut governor = Governor::new(Tier::High, true);
        let mut steps = Vec::new();
        for _ in 0..400 {
            let cost = if governor.tier() == Tier::High {
                9.0
            } else {
                5.0
            };
            steps.extend(governor.frame(1.0 / 60.0, cost, 60));
        }
        assert_eq!(steps, [Step::Simpler { tried: true }, Step::Measured]);
        assert_eq!(governor.tier(), Tier::Balanced);
        assert!(!governor.is_measuring());
    }

    #[test]
    fn the_orb_slows_down_where_nobody_looks_closely() {
        assert_eq!(frame_rate(Tier::High, 60, true, true), 60);
        assert_eq!(frame_rate(Tier::High, 30, true, false), 30); // Behind the chat.
        assert_eq!(frame_rate(Tier::High, 60, false, true), 10); // Another app in front.
        assert_eq!(frame_rate(Tier::High, 60, false, false), 60); // The same, but busy.
        assert_eq!(frame_rate(Tier::Lite, 30, true, false), 24);
        assert_eq!(frame_rate(Tier::Still, 60, true, false), 0);
    }
}
