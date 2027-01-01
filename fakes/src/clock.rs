use std::sync::Mutex;
use std::time::Duration;

use crafter_core::clock::Clock;
use jiff::Timestamp;

/// A clock that moves only when told to.
pub struct FakeClock(Mutex<Timestamp>);

impl FakeClock {
    pub fn at(start: Timestamp) -> Self {
        Self(Mutex::new(start))
    }

    #[allow(clippy::unwrap_used)] // A poisoned lock means the test already failed.
    pub fn advance(&self, by: Duration) {
        let mut now = self.0.lock().unwrap();
        *now = now.checked_add(by).unwrap();
    }
}

impl Clock for FakeClock {
    #[allow(clippy::unwrap_used)]
    fn now(&self) -> Timestamp {
        *self.0.lock().unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_only_when_advanced() {
        let start: Timestamp = "2026-12-25T10:00:00Z".parse().unwrap();
        let clock = FakeClock::at(start);
        assert_eq!(clock.now(), start);
        clock.advance(Duration::from_secs(90));
        assert_eq!(clock.now().to_string(), "2026-12-25T10:01:30Z");
    }
}
