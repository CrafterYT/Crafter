//! Model and reasoning effort are separate concepts (build spec, section 10.1).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EffortLevel {
    Low,
    Mid,
    High,
    #[serde(rename = "Extra High")]
    ExtraHigh,
    Max,
}

impl EffortLevel {
    pub const ALL: [Self; 5] = [Self::Low, Self::Mid, Self::High, Self::ExtraHigh, Self::Max];

    /// As the user reads it, and as it is written in files.
    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Mid => "Mid",
            Self::High => "High",
            Self::ExtraHigh => "Extra High",
            Self::Max => "Max",
        }
    }
}

/// What was asked for and what Claude Code really applied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffortStatus {
    pub requested: EffortLevel,
    /// `None` when no effort setting was passed and accepted.
    pub applied: Option<EffortLevel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_exactly_the_five_in_the_spec() {
        let labels: Vec<_> = EffortLevel::ALL
            .iter()
            .map(|level| serde_json::to_value(level).unwrap())
            .collect();
        assert_eq!(labels, EffortLevel::ALL.map(EffortLevel::label));
        assert_eq!(labels, ["Low", "Mid", "High", "Extra High", "Max"]);
    }
}
