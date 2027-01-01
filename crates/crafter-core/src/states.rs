//! State-machine helper, and the run lifecycle (build spec, section 6.3).
//!
//! State enums live here because events carry them to the GUI, which may only
//! depend on `crafter-core`.

use std::fmt::Debug;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("cannot go from {from} to {to}")]
pub struct IllegalTransition {
    pub from: String,
    pub to: String,
}

pub trait StateMachine: Copy + Debug {
    fn can_become(self, next: Self) -> bool;

    /// Moves to `next`, or leaves the state unchanged and reports why.
    fn transition(&mut self, next: Self) -> Result<(), IllegalTransition> {
        if !self.can_become(next) {
            return Err(IllegalTransition {
                from: format!("{self:?}"),
                to: format!("{next:?}"),
            });
        }
        *self = next;
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RunState {
    Received,
    Preflight,
    Planning,
    Running,
    Reviewing,
    Reporting,
    Done,
    Paused,
    Blocked,
    Failed,
    Cancelled,
    Interrupted,
}

impl RunState {
    pub fn is_final(self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Cancelled)
    }

    fn is_stage(self) -> bool {
        matches!(
            self,
            Self::Received
                | Self::Preflight
                | Self::Planning
                | Self::Running
                | Self::Reviewing
                | Self::Reporting
        )
    }
}

impl StateMachine for RunState {
    fn can_become(self, next: Self) -> bool {
        use RunState::*;
        if self.is_final() || self == next {
            return false;
        }
        match (self, next) {
            (_, Paused | Blocked | Failed | Cancelled | Interrupted) => true,
            // Leaving a hold returns to the stage the run was in.
            (Paused | Blocked | Interrupted, stage) => stage.is_stage(),
            (Received, Preflight)
            | (Preflight, Planning)
            | (Planning, Running)
            | (Running, Reviewing)
            | (Reviewing, Running | Reporting)
            | (Reporting, Done) => true,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use RunState::*;

    #[test]
    fn a_run_follows_the_documented_path() {
        let mut state = Received;
        for next in [Preflight, Planning, Running, Reviewing, Reporting, Done] {
            state.transition(next).unwrap();
        }
        assert_eq!(state, Done);
    }

    #[test]
    fn illegal_moves_are_refused_and_change_nothing() {
        let mut state = Received;
        assert!(state.transition(Running).is_err());
        assert_eq!(state, Received);
        for end in [Done, Failed, Cancelled] {
            assert!(!end.can_become(Running), "{end:?} must be final");
            assert!(!end.can_become(Paused), "{end:?} must be final");
        }
    }

    #[test]
    fn holds_return_to_a_stage_but_cannot_skip_to_done() {
        for hold in [Paused, Blocked, Interrupted] {
            assert!(Running.can_become(hold));
            assert!(hold.can_become(Running));
            assert!(!hold.can_become(Done));
        }
    }
}
