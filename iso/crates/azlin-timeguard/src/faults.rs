//! A model of a group whose clocks go wrong, for simulations: each server has a clock that can jump, time itself goes on, and the signed
//! time servers know it.
//!
//! Example: `book.jump(ClockFault { voter, by: Offset::Ahead(one_day) })` sets the clock of one server a day ahead. Its steady clock and
//! all other servers are not touched.

use std::collections::BTreeMap;

use azlin_proto::units::Millis;
use azlin_regbase::VoterId;

use crate::clock::{Offset, SteadyTime, WallTime};
use crate::sources::{
    ClockHealth, OperatorId, SourceCheck, SourceId, SourceKind, SourceReading, SourceRules,
};
use crate::voters::{Noted, VoterClocks, VoterSays};

/// The clock of one server jumps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClockFault {
    /// Whose clock.
    pub voter: VoterId,
    /// How far, from what it shows now.
    pub by: Offset,
}

/// Whether a fault could be applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Jumped {
    /// The clock shows another time now.
    Yes,
    /// The group has no such server.
    NoSuchVoter,
}

/// The clocks of all servers of a group.
#[derive(Clone, Debug)]
pub struct TimeBook {
    truth: WallTime,
    steady: SteadyTime,
    clocks: BTreeMap<VoterId, WallTime>,
}

impl TimeBook {
    /// All clocks show the true time.
    #[must_use]
    pub fn new(voters: &[VoterId], truth: WallTime) -> TimeBook {
        TimeBook {
            truth,
            steady: SteadyTime::after_start(Millis::ZERO),
            clocks: voters.iter().map(|voter| (*voter, truth)).collect(),
        }
    }

    /// Time goes on, for every clock alike.
    pub fn pass(&mut self, span: Millis) {
        self.truth = self.truth.later(span);
        self.steady = self.steady.later(span);
        for clock in self.clocks.values_mut() {
            *clock = clock.later(span);
        }
    }

    /// One clock jumps.
    pub fn jump(&mut self, fault: ClockFault) -> Jumped {
        let Some(clock) = self.clocks.get_mut(&fault.voter) else {
            return Jumped::NoSuchVoter;
        };
        *clock = match fault.by {
            Offset::Ahead(by) => clock.later(by),
            Offset::Behind(by) => clock.earlier(by),
        };
        Jumped::Yes
    }

    /// The true time.
    #[must_use]
    pub const fn truth(&self) -> WallTime {
        self.truth
    }

    /// The steady clock. The model has one for all servers.
    #[must_use]
    pub const fn steady(&self) -> SteadyTime {
        self.steady
    }

    /// What the clock of a server shows.
    #[must_use]
    pub fn wall(&self, voter: VoterId) -> Option<WallTime> {
        self.clocks.get(&voter).copied()
    }

    /// The heartbeats of all servers arrive. Each says what its clock shows, or that it does not trust it.
    pub fn heartbeats(&self, into: &mut VoterClocks, check: &SourceCheck, rules: &SourceRules) {
        for (voter, clock) in &self.clocks {
            let says = match check.health(*clock, self.steady, rules) {
                ClockHealth::Trusted(_) => VoterSays::Clock(*clock),
                ClockHealth::Untrusted(_) => VoterSays::NoTrustedClock,
            };
            let _: Noted = into.note(*voter, says, self.steady);
        }
    }

    /// The answers of so many honest operators, each exact to three seconds, as Roughtime servers are.
    #[must_use]
    pub fn signed_answers(&self, operators: u16) -> Vec<SourceReading> {
        (0..operators)
            .map(|number| SourceReading {
                source: SourceId::new(number),
                kind: SourceKind::Roughtime,
                operator: OperatorId::new(number),
                time: self.truth,
                radius: Millis::new(3_000),
                read_at: self.steady,
            })
            .collect()
    }
}
