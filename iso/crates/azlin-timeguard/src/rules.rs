//! The limits of this crate in one value, and what can be wrong with them.

use crate::mass::MassRules;
use crate::sources::SourceRules;
use crate::stamp::StampRules;
use crate::voters::VoterRules;

/// Why a limit was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RuleFault {
    /// A limit of zero would switch a check off, or stop everything. Neither is meant when a setting is missing.
    #[error("the limit `{0}` is zero")]
    Zero(&'static str),
    /// Two limits do not fit together, such as readings that count for longer than the clocks may differ.
    #[error("the limit `{small}` has to be smaller than `{large}`")]
    Order {
        /// The one that has to be smaller.
        small: &'static str,
        /// The other one.
        large: &'static str,
    },
}

/// Refuses a zero.
pub(crate) fn not_zero(name: &'static str, value: u64) -> Result<(), RuleFault> {
    match value {
        0 => Err(RuleFault::Zero(name)),
        _ => Ok(()),
    }
}

/// All limits of this crate, read once when the server starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimeRules {
    /// The signed time servers.
    pub(crate) sources: SourceRules,
    /// The heartbeats of the voters.
    pub(crate) voters: VoterRules,
    /// The stamps.
    pub(crate) stamp: StampRules,
    /// Mass deletions.
    pub(crate) mass: MassRules,
}

impl TimeRules {
    /// The numbers of planning/architecture.md section 2.4.
    pub const PLAN: TimeRules = TimeRules {
        sources: SourceRules::PLAN,
        voters: VoterRules::PLAN,
        stamp: StampRules::PLAN,
        mass: MassRules::PLAN,
    };

    /// Limits that fit together. A heartbeat has to be too old before it can be off by as much as two clocks may differ; otherwise a
    /// healthy voter whose heartbeat is late would look like one with a wrong clock.
    pub fn new(
        sources: SourceRules,
        voters: VoterRules,
        stamp: StampRules,
        mass: MassRules,
    ) -> Result<TimeRules, RuleFault> {
        if voters.reading_lasts() >= sources.offset() {
            return Err(RuleFault::Order {
                small: "reading_lasts",
                large: "offset",
            });
        }
        Ok(TimeRules {
            sources,
            voters,
            stamp,
            mass,
        })
    }

    /// The limits for the time servers.
    #[must_use]
    pub const fn sources(&self) -> &SourceRules {
        &self.sources
    }

    /// The limits for the heartbeats.
    #[must_use]
    pub const fn voters(&self) -> &VoterRules {
        &self.voters
    }
}

#[cfg(test)]
#[path = "rules_test.rs"]
mod rules_test;
