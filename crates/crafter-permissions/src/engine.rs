//! The decision itself: no files, no clock, the same answer for the same question.

use crafter_core::event::Zone;
use crafter_core::ids::{AgentId, RunId};
use crafter_core::zones::{Decision, Grant, Op, Outcome, Policy, Remembered, Until};
use jiff::Timestamp;

use crate::places::Place;

/// Folders with these names hold keys, or settings that could switch the lock off.
pub(crate) const LOCKED_NAMES: [&str; 6] = [
    ".CLAUDE",
    ".SSH",
    ".GNUPG",
    ".AWS",
    ".GIT-CREDENTIALS",
    ".CLAUDE.JSON",
];

#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    pub agent: &'a AgentId,
    pub role: &'a str,
    pub run: Option<&'a RunId>,
    pub op: Op,
    pub place: &'a Place,
}

/// Everything a decision depends on, besides the question and the time.
#[derive(Debug, Clone, Default)]
pub struct Book {
    pub rules: Vec<(Place, Zone)>,
    /// Locked no matter what the rules say.
    pub always: Vec<Place>,
    pub grants: Vec<(Place, Grant)>,
    pub remembered: Vec<(Place, Remembered)>,
    pub policy: Policy,
}

impl Book {
    pub fn is_always_locked(&self, place: &Place) -> bool {
        place.names().any(|name| LOCKED_NAMES.contains(&name))
            || self.always.iter().any(|locked| locked.covers(place))
    }

    /// The zone of a place and the rule it comes from.
    pub fn zone(&self, place: &Place) -> (Zone, Option<&Place>) {
        self.rules
            .iter()
            .filter(|(at, _)| at.covers(place))
            .max_by_key(|(at, _)| at.depth())
            .map_or((Zone::Red, None), |(at, zone)| (*zone, Some(at)))
    }
}

pub(crate) fn strictness(zone: Zone) -> u8 {
    match zone {
        Zone::Green => 0,
        Zone::Yellow => 1,
        Zone::Red => 2,
    }
}

pub fn decide(request: &Request<'_>, book: &Book, now: Timestamp) -> Decision {
    let Request { op, place, .. } = *request;
    // Deleting a folder also deletes what is locked inside it.
    let reaches = |other: &Place| op == Op::Delete && place.covers(other);
    if book.is_always_locked(place) || book.always.iter().any(reaches) {
        return Decision {
            outcome: Outcome::Deny,
            zone: Zone::Red,
            rule: None,
            grant: None,
            always: true,
            reason: "Always locked. It protects keys, passwords or Crafter itself.".into(),
        };
    }
    let (mut zone, mut rule) = book.zone(place);
    for (at, inside) in &book.rules {
        if reaches(at) && strictness(*inside) > strictness(zone) {
            (zone, rule) = (*inside, Some(at));
        }
    }
    let decision = |outcome, grant: Option<String>, reason: &str| Decision {
        outcome,
        zone,
        rule: rule.map(ToString::to_string),
        grant,
        always: false,
        reason: reason.into(),
    };
    match zone {
        Zone::Green => return decision(Outcome::Allow, None, "Green: full go."),
        Zone::Yellow if op == Op::Read && book.policy.yellow_reads_free => {
            return decision(Outcome::Allow, None, "Yellow, where reading is free.");
        }
        _ => {}
    }
    let granted = book.grants.iter().find(|(at, grant)| {
        grant.agent == *request.agent
            && grant.ops.contains(&op)
            // An answer to a yellow question opens nothing that is red.
            && strictness(grant.zone) >= strictness(zone)
            && at.covers(place)
            && is_running(&grant.until, request.run, now)
    });
    if let Some((_, grant)) = granted {
        return decision(Outcome::Allow, Some(grant.id.clone()), "You granted this.");
    }
    if zone == Zone::Red {
        let reason = match rule {
            Some(_) => "Red: locked.",
            None => "Not listed, so it is locked.",
        };
        return decision(Outcome::Deny, None, reason);
    }
    let remembered = book.remembered.iter().find(|(at, known)| {
        known.role == request.role
            && known.op == op
            && op.can_be_remembered()
            && at.covers(place)
            && known.until.is_none_or(|until| now < until)
    });
    match remembered {
        Some((_, known)) => decision(
            Outcome::Allow,
            Some(known.id.clone()),
            "You allowed this for good.",
        ),
        None => decision(Outcome::Ask, None, "Yellow: ask first."),
    }
}

fn is_running(until: &Until, run: Option<&RunId>, now: Timestamp) -> bool {
    match until {
        Until::Run(of) => run == Some(of),
        Until::At(end) => now < *end,
    }
}
