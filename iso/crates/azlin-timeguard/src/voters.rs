//! What the clocks of the voters show together (planning/architecture.md section 2.4 "a destructive step that depends on time runs only
//! once a majority of the voters agree its time has passed").
//!
//! Every voter sends what its clock shows with its heartbeat. The leader keeps the latest reading of each ([`VoterClocks`]) and asks one
//! question of them: up to which time does a majority of ALL voters agree? Voters that are down count as "does not agree".
//!
//! Example with three voters: the clocks show 12:00:00, 12:00:01 and tomorrow. Two of three show 12:00:01 or later, so the majority has
//! reached 12:00:01, and the one that shows tomorrow does not matter. If the third is down, the two that are left have both reached
//! 12:00:00 only.
//!
//! When all voters are heard, this is the median of their clocks.
//!
//! A voter also says whether it has held its clock against the signed time servers. A clock that nobody could compare is good enough for the
//! time of an entry, and not for the question whether something has passed ([`Whose`]).

use std::collections::BTreeMap;

use azlin_proto::units::Millis;
use azlin_regbase::{LeaderTime, VoterId};

use crate::clock::{Elapsed, SteadyTime, WallTime};
use crate::rules::{not_zero, RuleFault};
use crate::sources::ClockHealth;

/// A group has one, three or five voters. While its voters change there can be some more for a moment.
pub const MAX_VOTERS: usize = 9;

/// How long a heartbeat counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoterRules {
    reading_lasts: Millis,
}

impl VoterRules {
    /// Five seconds (est.): many heartbeats, and shorter than the ten seconds that two clocks may differ.
    pub const PLAN: VoterRules = VoterRules {
        reading_lasts: Millis::new(5_000),
    };

    /// Another limit, for a test cluster. A zero is refused.
    pub fn new(reading_lasts: Millis) -> Result<VoterRules, RuleFault> {
        not_zero("reading_lasts", reading_lasts.get())?;
        Ok(VoterRules { reading_lasts })
    }

    /// How long a heartbeat counts.
    #[must_use]
    pub const fn reading_lasts(&self) -> Millis {
        self.reading_lasts
    }
}

/// What a voter says about its clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoterSays {
    /// It shows this time, and it fits the signed time.
    Clock(WallTime),
    /// It shows this time, and the voter has no signed time to hold it against.
    NotCompared(WallTime),
    /// Its clock is wrong. It agrees to no time.
    NoTrustedClock,
}

impl VoterSays {
    /// What a voter says whose clock shows `wall`.
    ///
    /// Caller: every voter, for its heartbeat, and the leader for itself.
    #[must_use]
    pub const fn of(wall: WallTime, health: ClockHealth) -> VoterSays {
        match health {
            ClockHealth::Trusted(_) => VoterSays::Clock(wall),
            ClockHealth::NotCompared(_) => VoterSays::NotCompared(wall),
            ClockHealth::Untrusted(_) => VoterSays::NoTrustedClock,
        }
    }

    /// The time, if this voter counts.
    const fn time(self, whose: Whose) -> Option<WallTime> {
        match (self, whose) {
            (VoterSays::Clock(time), Whose::Compared | Whose::NotWrong)
            | (VoterSays::NotCompared(time), Whose::NotWrong) => Some(time),
            (VoterSays::NotCompared(_), Whose::Compared)
            | (VoterSays::NoTrustedClock, Whose::Compared | Whose::NotWrong) => None,
        }
    }
}

/// Which voters count for a question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whose {
    /// Those whose clock fits the signed time: for the question whether something has passed.
    Compared,
    /// All but those whose clock is wrong: for the time of an entry.
    NotWrong,
}

/// The latest word of one voter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Heard {
    NotYet,
    At { says: VoterSays, at: SteadyTime },
}

/// Why a list of voters was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum VotersFault {
    /// Without voters there is no majority.
    #[error("a group without voters")]
    Nobody,
    /// More than [`MAX_VOTERS`].
    #[error("a group with more than {} voters", MAX_VOTERS)]
    TooMany,
    /// The same voter twice would count twice.
    #[error("voter {0} is listed twice")]
    Twice(VoterId),
}

/// What became of a heartbeat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Noted {
    /// It is the latest word of this voter.
    Taken,
    /// The sender is not a voter of the group. Its clock does not count.
    NotAVoter,
    /// A later word of the same voter is here already.
    OlderThanKnown,
}

/// The latest word of each voter of one group. The leader makes a new one when it takes office and when the voters change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoterClocks {
    heard: BTreeMap<VoterId, Heard>,
}

/// How far the majority of the voters is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MajorityClock {
    /// More than half of all voters show this time or a later one.
    Reached(WallTime),
    /// Too few voters that count were heard lately.
    TooFewHeard {
        /// How many were heard.
        heard: usize,
        /// How many a majority has.
        needed: usize,
    },
}

impl VoterClocks {
    /// The voters of the group. None of them has been heard yet.
    pub fn new(voters: &[VoterId]) -> Result<VoterClocks, VotersFault> {
        if voters.is_empty() {
            return Err(VotersFault::Nobody);
        }
        if voters.len() > MAX_VOTERS {
            return Err(VotersFault::TooMany);
        }
        let mut heard = BTreeMap::new();
        for voter in voters {
            if heard.insert(*voter, Heard::NotYet).is_some() {
                return Err(VotersFault::Twice(*voter));
            }
        }
        Ok(VoterClocks { heard })
    }

    /// Takes the word of a voter that arrived at `at`.
    pub fn note(&mut self, voter: VoterId, says: VoterSays, at: SteadyTime) -> Noted {
        let Some(slot) = self.heard.get_mut(&voter) else {
            return Noted::NotAVoter;
        };
        match *slot {
            Heard::At { at: known, .. } if known > at => Noted::OlderThanKnown,
            Heard::At { .. } | Heard::NotYet => {
                *slot = Heard::At { says, at };
                Noted::Taken
            }
        }
    }

    /// How many voters the group has.
    #[must_use]
    pub fn count(&self) -> usize {
        self.heard.len()
    }

    /// How many voters are more than half.
    #[must_use]
    pub fn majority(&self) -> usize {
        self.heard.len() / 2 + 1
    }

    /// The voters that count and were heard lately, with their times.
    fn fresh(
        &self,
        whose: Whose,
        now: SteadyTime,
        rules: &VoterRules,
    ) -> impl Iterator<Item = (VoterId, WallTime)> + '_ {
        let lasts = rules.reading_lasts;
        self.heard
            .iter()
            .filter_map(move |(voter, heard)| match *heard {
                Heard::NotYet => None,
                Heard::At { says, at } => match now.since(at) {
                    Elapsed::Passed(age) if age <= lasts => {
                        says.time(whose).map(|time| (*voter, time))
                    }
                    Elapsed::Passed(_) | Elapsed::NotTheSameClock => None,
                },
            })
    }

    /// The latest time that more than half of all voters have reached, by the clocks that count. The others count as "not reached".
    #[must_use]
    pub fn majority_clock(
        &self,
        whose: Whose,
        now: SteadyTime,
        rules: &VoterRules,
    ) -> MajorityClock {
        let needed = self.majority();
        let times: Vec<WallTime> = self
            .fresh(whose, now, rules)
            .map(|(_, time)| time)
            .collect();
        let heard = times.len();
        times
            .iter()
            .copied()
            .filter(|time| times.iter().filter(|other| *other >= time).count() >= needed)
            .max()
            .map_or(
                MajorityClock::TooFewHeard { heard, needed },
                MajorityClock::Reached,
            )
    }

    /// A voter other than `me` that was heard lately: the one that can lead when this server cannot. One whose clock fits the signed time
    /// comes first, and one whose clock is wrong is never named.
    pub(crate) fn other_with_a_clock(
        &self,
        me: VoterId,
        now: SteadyTime,
        rules: &VoterRules,
    ) -> Option<VoterId> {
        let first = |whose| {
            let mut others = self.fresh(whose, now, rules);
            others.find(|(voter, _)| *voter != me)
        };
        first(Whose::Compared)
            .or_else(|| first(Whose::NotWrong))
            .map(|(voter, _)| voter)
    }

    /// How many voters whose clock fits the signed time lie within `reach` of `time`.
    pub(crate) fn near(
        &self,
        time: WallTime,
        reach: Millis,
        now: SteadyTime,
        rules: &VoterRules,
    ) -> usize {
        self.fresh(Whose::Compared, now, rules)
            .filter(|(_, clock)| clock.seen_from(time).size() <= reach)
            .count()
    }
}

/// Whether a time has passed for the group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Passed {
    /// More than half of the voters say so.
    Yes,
    /// They do not.
    NotYet,
    /// Too few were heard whose clock fits the signed time. It is not a yes.
    Unknown {
        /// How many were heard.
        heard: usize,
        /// How many a majority has.
        needed: usize,
    },
}

/// Whether more than half of the voters agree that `target` has passed, each by a clock that fits the signed time. Asked before a purge, before
/// the end of a hold and of a lock, and before the end of every wait that gives somebody a key or a right.
///
/// Without signed time the answer is [`Passed::Unknown`]. NTP is not signed, and a server that has just started knows no earlier time. So
/// somebody who holds back the signed answers and gives the unsigned ones himself could otherwise end each wait.
///
/// Example: a thief has Anna's paper code and asks for a new device. That takes 48 hours, so that she can say no. He cannot make them pass by
/// cutting the servers off from the time servers.
///
/// `voters` has the word of this server too, noted in the same moment: a single voter that has written no entry for five seconds would
/// otherwise wait for itself.
#[must_use]
pub fn time_has_passed(
    target: LeaderTime,
    voters: &VoterClocks,
    now: SteadyTime,
    rules: &VoterRules,
) -> Passed {
    match voters.majority_clock(Whose::Compared, now, rules) {
        MajorityClock::Reached(time) if time >= WallTime::from_leader(target) => Passed::Yes,
        MajorityClock::Reached(_) => Passed::NotYet,
        MajorityClock::TooFewHeard { heard, needed } => Passed::Unknown { heard, needed },
    }
}

#[cfg(test)]
#[path = "voters_test.rs"]
mod voters_test;
