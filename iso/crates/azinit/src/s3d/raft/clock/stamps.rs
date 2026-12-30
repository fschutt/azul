//! The time that this server writes into the entries while it leads its metadata group.
//!
//! A wait ends by the time of an entry and by nothing else. Example: the paper with Anna's code lets a new computer in after 48 hours. When
//! the leader took that time from its own clock, one jump of the clock would let everybody in who waits, at once. So the leader makes it
//! with [`Stamper`]: from its clock, from the steady clock that nobody can set, and from what more than half of the voters show.
//!
//! ```text
//!  another server led  ->  this one leads: it reads the latest time in the log  ->  every entry gets its time here
//!                          (once in each term, before its first entry)
//! ```
//!
//! With the time comes one word, [`Sure`]. While the group is not sure of the time, files are saved, people sign in, and whoever wants to
//! stop something can do it. No wait begins with such an entry, and none ends.

use std::collections::BTreeSet;

use azlin_proto::time_doc::EntryTimes;
use azlin_regbase::{LeaderTime, VoterId};
use azlin_timeguard::clock::Elapsed;
use azlin_timeguard::sources::UntrustedWhy;
use azlin_timeguard::voters::{MajorityClock, VotersFault};
use azlin_timeguard::{
    time_has_passed, Held, How, Leadership, Passed, Stamp, Stamper, SteadyTime, Sure, VoterClocks,
    Whose,
};

use super::{ClockOf, Doubt, Known, Moment, TimeKeeper, TimeSays};

/// Whether this server makes the times of the entries.
#[derive(Debug)]
pub(super) enum Office {
    /// Another server leads, or this one has made none since it leads.
    NotTaken,
    /// It leads.
    Taken(Term),
}

/// One term in which this server leads.
#[derive(Debug)]
pub(super) struct Term {
    number: u64,
    stamps: Stamper,
    /// The one that it made last, for the status.
    last: Option<Stamp>,
}

/// Why there is no time for an entry. It is not logged then, and whoever sent it tries again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoStamp {
    /// [`TimeKeeper::take_office`] comes first.
    #[error("this server has only just begun to lead")]
    NotInOffice,
    /// So few answer that no entry could count. Without their clocks it would get the time of the entry before it, which can be hours old.
    #[error("{heard} voters answered lately, {needed} are needed")]
    TooFewAnswer {
        /// How many answered, with this server.
        heard: usize,
        /// How many are more than half.
        needed: usize,
    },
    /// The group has no voters that could be asked.
    #[error("{0}")]
    Voters(VotersFault),
}

/// Who leads the group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leads<'a> {
    /// This server, in `term`.
    Me {
        /// The number of the term.
        term: u64,
        /// The servers that vote, as in [`TimeKeeper::stamp`].
        voters: &'a [BTreeSet<u64>],
    },
    /// Another one, or nobody.
    NotMe,
}

/// Why this server signs no paper now. Whoever wanted one asks again in a moment, and by then another server may lead.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotSigned {
    /// Its clock does not fit the signed time.
    #[error("the clock of this server is wrong: {0}")]
    ClockIsWrong(UntrustedWhy),
    /// It cannot compare its clock, and those of the voters do not help.
    #[error("this server does not know what time it is: {0}")]
    StandsStill(Held),
    /// It cannot ask the voters.
    #[error("this server does not know what time it is: {0}")]
    NoStamp(NoStamp),
}

/// A time as an entry of the log has it.
#[must_use]
pub fn in_an_entry(time: LeaderTime) -> i64 {
    i64::try_from(time.as_secs()).unwrap_or(i64::MAX)
}

impl TimeKeeper {
    /// Whether this server makes the times of the entries in this term already.
    #[must_use]
    pub fn holds_office(&self, term: u64) -> bool {
        match &self.known().office {
            Office::NotTaken => false,
            Office::Taken(now) => now.number == term,
        }
    }

    /// This server leads in `term`. `last` is the latest time in its log, also of entries that do not count yet.
    ///
    /// Two entries can be the first ones at the same moment, and both come here. The second call changes nothing, because the first one may
    /// have made a time already.
    pub fn take_office(&self, term: u64, last: LeaderTime) {
        let moment = self.clocks.moment();
        let mut known = self.known();
        if let Office::Taken(now) = &known.office {
            if now.number >= term {
                return;
            }
        }
        let last = match known.clock_of {
            ClockOf::Machine => last,
            // the test let a year go by and took it back: the time of its cluster goes back too
            ClockOf::Test => last.min(moment.wall.whole_secs()),
        };
        known.office = Office::Taken(Term {
            number: term,
            stamps: Stamper::taking_office(self.me, last, self.rules),
            last: None,
        });
    }

    /// The time for the next entry in `term`. `voters` are the servers that vote; while they change these are two sets, and the slower one
    /// decides.
    ///
    /// # Errors
    ///
    /// [`NoStamp`]: the entry cannot be logged now.
    pub fn stamp(&self, term: u64, voters: &[BTreeSet<u64>]) -> Result<Stamp, NoStamp> {
        let moment = self.clocks.moment();
        self.look(moment);
        let mut known = self.known();
        let mut stamps = match &known.office {
            Office::Taken(now) if now.number == term => now.stamps.clone(),
            Office::Taken(_) | Office::NotTaken => return Err(NoStamp::NotInOffice),
        };
        let stamp = self.next(&known, &mut stamps, voters, moment)?;
        match stamp.sure {
            Sure::Agreed => known.agreed = known.agreed.max(stamp.time),
            Sure::NotAgreed => {}
        }
        known.office = Office::Taken(Term {
            number: term,
            stamps,
            last: Some(stamp),
        });
        Ok(stamp)
    }

    /// The time for a paper that this server signs now. It is only for signing: whether something is over is a question for
    /// [`TimeKeeper::stamp`] and for the time that stands in an entry.
    ///
    /// Example: the leader signs a pass that lets Anna's phone in for an hour. With a clock that is a year ahead it would sign one for a year
    /// and an hour, so it signs none.
    ///
    /// A clock that fits the signed time is enough. Without signed time the clocks of the voters hold back the one of the leader.
    ///
    /// # Errors
    ///
    /// [`NotSigned`]: there is no such time now.
    pub fn to_sign(&self, leads: Leads<'_>) -> Result<LeaderTime, NotSigned> {
        let moment = self.clocks.moment();
        let own = moment.wall.whole_secs();
        match self.look(moment) {
            TimeSays::Certain(_) => return Ok(own),
            TimeSays::NotCertain(Doubt::Wrong(why)) => return Err(NotSigned::ClockIsWrong(why)),
            TimeSays::NotCertain(Doubt::NoServers(_) | Doubt::NotCompared(_)) => {}
        }
        let (term, voters) = match leads {
            Leads::Me { term, voters } => (term, voters),
            Leads::NotMe => return Ok(own),
        };
        let known = self.known();
        let mut stamps = match &known.office {
            Office::Taken(now) if now.number == term => now.stamps.clone(),
            // its first entry comes with the next order
            Office::Taken(_) | Office::NotTaken => {
                Stamper::taking_office(self.me, known.agreed, self.rules)
            }
        };
        let stamp = self
            .next(&known, &mut stamps, voters, moment)
            .map_err(NotSigned::NoStamp)?;
        match stamp.how {
            How::Clock | How::SlowedBySteadyClock(_) | How::SlowedByVoters(_) => Ok(stamp.time),
            How::Held(why) => Err(NotSigned::StandsStill(why)),
        }
    }

    /// The latest time on which the group agreed while this server led it. The log can have a later one, of another leader.
    #[must_use]
    pub fn last_agreed(&self) -> LeaderTime {
        self.known().agreed
    }

    fn next(
        &self,
        known: &Known,
        stamps: &mut Stamper,
        voters: &[BTreeSet<u64>],
        moment: Moment,
    ) -> Result<Stamp, NoStamp> {
        self.enough_answer(known, voters, moment.steady)?;
        let mut sets = self
            .clocks_of(known, voters, moment)
            .map_err(NoStamp::Voters)?;
        let rules = self.rules.voters();
        // the set of which most are not that far yet, or of which too few know the time
        let reached = |clocks: &VoterClocks| match clocks.majority_clock(
            Whose::NotWrong,
            moment.steady,
            rules,
        ) {
            MajorityClock::Reached(time) => Some(time),
            MajorityClock::TooFewHeard { .. } => None,
        };
        let slowest = (0..sets.len()).min_by_key(|at| sets.get(*at).map(reached));
        let Some(slowest) = slowest else {
            return Err(NoStamp::Voters(VotersFault::Nobody));
        };
        let mut slowest = sets.swap_remove(slowest);
        let mut stamp = stamps.next(moment.wall, moment.steady, &known.check, &mut slowest);
        // the others have to be sure as well
        for clocks in &sets {
            match time_has_passed(stamp.time, clocks, moment.steady, rules) {
                Passed::Yes => {}
                no @ (Passed::NotYet | Passed::Unknown { .. }) => {
                    stamp.agreed = no;
                    stamp.sure = Sure::NotAgreed;
                }
            }
        }
        Ok(stamp)
    }

    /// Who should lead in `term`, as far as the clocks are concerned. While the voters change nobody hands over.
    #[must_use]
    pub fn leadership(&self, term: u64, voters: &[BTreeSet<u64>]) -> Leadership {
        let moment = self.clocks.moment();
        let known = self.known();
        let now = match &known.office {
            Office::Taken(now) if now.number == term => now,
            Office::Taken(_) | Office::NotTaken => return Leadership::Keep,
        };
        match self.clocks_of(&known, voters, moment).as_deref() {
            Ok([clocks]) => now.stamps.leadership(moment.steady, clocks),
            Ok(_) | Err(_) => Leadership::Keep,
        }
    }

    /// Whether more than half of each set have answered lately, whatever they said about their clocks.
    fn enough_answer(
        &self,
        known: &Known,
        voters: &[BTreeSet<u64>],
        now: SteadyTime,
    ) -> Result<(), NoStamp> {
        let lasts = self.rules.voters().reading_lasts();
        let is_there = |voter: u64| {
            let voter = VoterId::new(voter);
            let heard = known.peers.get(&voter).map(|heard| now.since(heard.at));
            voter == self.me || matches!(heard, Some(Elapsed::Passed(age)) if age <= lasts)
        };
        for set in voters {
            let heard = set.iter().filter(|voter| is_there(**voter)).count();
            let needed = set.len() / 2 + 1;
            if heard < needed {
                return Err(NoStamp::TooFewAnswer { heard, needed });
            }
        }
        Ok(())
    }
}

impl Office {
    /// The line of the status about the time of the entries.
    pub(super) fn status(&self) -> EntryTimes {
        let stamp = match self {
            Office::Taken(Term {
                last: Some(stamp), ..
            }) => stamp,
            Office::Taken(Term { last: None, .. }) | Office::NotTaken => {
                return EntryTimes::NotMade
            }
        };
        match (stamp.sure, stamp.how) {
            (Sure::Agreed, _) => EntryTimes::Agreed,
            (Sure::NotAgreed, How::Held(why)) => EntryTimes::StandStill {
                text: why.to_string(),
            },
            (
                Sure::NotAgreed,
                How::Clock | How::SlowedBySteadyClock(_) | How::SlowedByVoters(_),
            ) => EntryTimes::NotAgreed {
                text: match stamp.agreed {
                    Passed::Yes => "it was slowed down, or the leader has no signed time".to_owned(),
                    Passed::NotYet => "most voters are not that far yet".to_owned(),
                    Passed::Unknown { heard, needed } => format!(
                        "{heard} voters have compared their clock with the signed time, {needed} are needed"
                    ),
                },
            },
        }
    }
}

#[cfg(test)]
#[path = "stamps_test.rs"]
mod tests;
