//! Zones, the rules about them, and what agents were allowed beyond the rules.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::event::Zone;
use crate::ids::{AgentId, RunId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Op {
    Read,
    Create,
    Edit,
    Delete,
    Run,
}

impl Op {
    pub const ALL: [Self; 5] = [
        Self::Read,
        Self::Create,
        Self::Edit,
        Self::Delete,
        Self::Run,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Create => "create",
            Self::Edit => "edit",
            Self::Delete => "delete",
            Self::Run => "run",
        }
    }

    /// "Always allow this" is never possible for deleting and for running programs.
    pub fn can_be_remembered(self) -> bool {
        matches!(self, Self::Read | Self::Create | Self::Edit)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub path: String,
    pub zone: Zone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Lasts {
    Once,
    FiveMinutes,
    #[default]
    QuarterHour,
    Hour,
    Run,
}

impl Lasts {
    pub const ALL: [Self; 5] = [
        Self::Once,
        Self::FiveMinutes,
        Self::QuarterHour,
        Self::Hour,
        Self::Run,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Once => "one action",
            Self::FiveMinutes => "5 minutes",
            Self::QuarterHour => "15 minutes",
            Self::Hour => "1 hour",
            Self::Run => "this run",
        }
    }

    pub fn minutes(self) -> Option<i64> {
        match self {
            Self::FiveMinutes => Some(5),
            Self::QuarterHour => Some(15),
            Self::Hour => Some(60),
            Self::Once | Self::Run => None,
        }
    }
}

/// The switches that count for all zones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Policy {
    pub soft_delete: bool,
    pub yellow_reads_free: bool,
    pub red_grants_read_only: bool,
    pub red_grant_lasts: Lasts,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            soft_delete: true,
            yellow_reads_free: true,
            red_grants_read_only: true,
            red_grant_lasts: Lasts::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Until {
    Run(RunId),
    At(Timestamp),
}

/// Something one agent may do for a while.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grant {
    pub id: String,
    pub agent: AgentId,
    pub path: String,
    pub ops: Vec<Op>,
    /// The strictest zone it opens.
    pub zone: Zone,
    pub until: Until,
}

/// "Always allow this" for a role. Yellow only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Remembered {
    pub id: String,
    pub role: String,
    pub op: Op,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<Timestamp>,
    #[serde(default)]
    pub used: u32,
}

/// Everything the Zones page lists.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Zones {
    pub rules: Vec<Rule>,
    pub policy: Policy,
    pub grants: Vec<Grant>,
    pub remembered: Vec<Remembered>,
    /// The rules could not be read, so everything is locked.
    #[serde(default)]
    pub problem: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Allow,
    Ask,
    Deny,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    pub outcome: Outcome,
    pub zone: Zone,
    /// The rule that decided. Nothing if the place is not listed.
    pub rule: Option<String>,
    /// The grant or remembered decision that allowed it.
    pub grant: Option<String>,
    /// Locked no matter what the rules say.
    pub always: bool,
    pub reason: String,
}

/// A folder in the tree of the Zones page, or a path that is being tested.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZonedPath {
    pub path: String,
    pub name: String,
    pub zone: Zone,
    pub rule: Option<String>,
    /// The rule is its own, not one of a folder above.
    pub own: bool,
    pub always: bool,
    /// A drive, a system folder or the user's own folder.
    pub sensitive: bool,
    /// Files that look like keys or passwords are in it. Only looked up for one path.
    pub secrets: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ZonesCommand {
    SetRule {
        path: String,
        zone: Zone,
    },
    RemoveRule(String),
    SetPolicy(Policy),
    /// Ends a grant now.
    Revoke(String),
    Forget(String),
    /// Puts a broken file aside and uses the last rules that worked.
    Repair,
}
