//! The time that the leader writes into an entry (planning/architecture.md section 2.4 "the stamp may not run ahead of the leader's
//! steady clock since its previous entry, nor past the median of the voters' clocks").
//!
//! [`Stamper::next`] is asked once for every entry. It takes the clock of the leader and then holds four things against it:
//!
//! 1. **The signed time.** A clock that is more than ten seconds off is not used ([`crate::sources`]). A clock that nobody could compare is
//!    used, or the ones of the voters when it is behind them: somebody else's time servers must not be able to stop a cluster by being
//!    switched off.
//! 2. **The steady clock.** Since the leader took office, the stamps cannot have run further than time itself. The limit is one line that
//!    is drawn when the leader takes office; it is not an allowance for each entry. With an allowance of a second for each entry, a
//!    leader who writes 500 entries in a second could let an hour go by in eight seconds.
//! 3. **The voters.** The stamp is not later than what more than half of the voters show ([`crate::voters`]).
//! 4. **The log.** A stamp is never earlier than the one before.
//!
//! When the clock is wrong, the stamp stays what it was. Then the time of the group stands still: a hold ends late and never early.
//! Because a group whose time stands still for long is of no use either, [`Stamper::leadership`] says after a minute that a server with a
//! good clock should lead.
//!
//! Each stamp says beside the time whether the group is sure of it ([`Stamp::sure`]). The leader writes both into the entry. Files are saved
//! in any case. An entry whose time is not agreed neither begins nor ends a wait, and a purge does not go by it either.
//!
//! Why it does not begin one: the time stands still at 12:00 for thirty hours. In the last of them a thief asks for a new device, which
//! takes 48 hours, and the entry says 12:00. When the time is known again it jumps by thirty hours, and only 19 are left for the owner to
//! say no.
//!
//! Example: the last entry has 12:00:00. Five seconds later the clock of the leader shows 12:00:14, because somebody set it by nine
//! seconds. The stamp is 12:00:05. The clock and the line come together again over the next hours.

use azlin_proto::units::Millis;
use azlin_regbase::{LeaderTime, VoterId};

use crate::clock::{Elapsed, SteadyTime, WallTime};
use crate::rules::{not_zero, RuleFault, TimeRules};
use crate::sources::{ClockHealth, SourceCheck, UntrustedWhy};
use crate::voters::{time_has_passed, MajorityClock, Noted, Passed, VoterClocks, VoterSays, Whose};

/// A millionth, for rates.
const MILLION: u64 = 1_000_000;

/// The limits of the stamps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StampRules {
    catch_up_ppm: u32,
    behind_is_normal: Millis,
    tell_from: Millis,
    hand_over_after: Millis,
}

impl StampRules {
    /// The numbers of section 2.4 and of the rule that the group has today:
    ///
    /// - the line may run faster than the steady clock by 500 millionths (est.). A quartz is off by less than a hundred, so stamps that
    ///   fell behind can catch up, by some 40 seconds in a day;
    /// - a new leader may be 600 seconds behind the log before somebody is told (`LEADER_TIME_LEAD_MAX`);
    /// - stamps that lie ten seconds behind the clock are told as well;
    /// - after a minute (est.) without a usable clock another server should lead.
    pub const PLAN: StampRules = StampRules {
        catch_up_ppm: 500,
        behind_is_normal: Millis::new(600_000),
        tell_from: Millis::new(10_000),
        hand_over_after: Millis::new(60_000),
    };

    /// Other limits, for a test cluster. A zero is refused.
    pub fn new(
        catch_up_ppm: u32,
        behind_is_normal: Millis,
        tell_from: Millis,
        hand_over_after: Millis,
    ) -> Result<StampRules, RuleFault> {
        not_zero("catch_up_ppm", u64::from(catch_up_ppm))?;
        not_zero("behind_is_normal", behind_is_normal.get())?;
        not_zero("tell_from", tell_from.get())?;
        not_zero("hand_over_after", hand_over_after.get())?;
        Ok(StampRules {
            catch_up_ppm,
            behind_is_normal,
            tell_from,
            hand_over_after,
        })
    }

    /// How far the line may have run after `span`.
    fn pace(&self, span: Millis) -> Millis {
        let extra = span.get().saturating_mul(u64::from(self.catch_up_ppm)) / MILLION;
        span.saturating_add(Millis::new(extra))
    }
}

/// Why the time of the group stands still.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Held {
    /// The clock of the leader is wrong, or the time servers contradict each other.
    #[error("the leader does not trust its clock: {0}")]
    OwnClock(UntrustedWhy),
    /// The steady clock of the leader counted backwards. No reading of it can be used any more.
    #[error("the steady clock of the leader went back")]
    SteadyClockWentBack,
    /// Fewer than half of the voters were heard lately.
    #[error("{heard} voters were heard lately, {needed} are needed")]
    TooFewVotersHeard {
        /// How many were heard.
        heard: usize,
        /// How many a majority has.
        needed: usize,
    },
    /// The last entry of the log has a later time than the clocks have now. Some leader before this one was ahead.
    #[error("the log is {} seconds ahead of the clocks", .0.whole_secs().get())]
    LogIsAhead(Millis),
}

/// What decided the stamp.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    /// The clock of the leader. When it could not be compared and is behind the clocks of more than half of the voters, it is theirs.
    Clock,
    /// The steady clock: the clock of the leader is this much further than time itself has run.
    SlowedBySteadyClock(Millis),
    /// The voters: more than half of them are not that far yet, by so much.
    SlowedByVoters(Millis),
    /// The stamp is the one of the last entry again.
    Held(Held),
}

/// Whether the group is sure that the time of an entry is the right one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sure {
    /// The clock of the leader fits the signed time, more than half of the voters say by such clocks that the stamp has passed, and the
    /// stamp is not far behind the clock.
    Agreed,
    /// One of the three is missing. A wait that gives somebody a key or a right neither begins nor ends with this entry.
    NotAgreed,
}

/// A stamp for one entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    /// What is written into the entry.
    pub time: LeaderTime,
    /// How it came about, for the status page.
    pub how: How,
    /// Whether the group is sure of the time. It goes into the entry too.
    pub sure: Sure,
    /// Whether the voters agree that this time has passed, for the status page.
    pub agreed: Passed,
}

/// What an operator is told about the time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    /// A clock ran further than time did.
    TimeJump,
    /// It is not known how late it is.
    TimeUntrusted,
}

impl Page {
    /// The word in the page and in the status document. It stays the same between releases.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Page::TimeJump => "time-jump",
            Page::TimeUntrusted => "time-untrusted",
        }
    }
}

/// Whether an operator has to look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tells {
    /// All is as it should be, or it passes by itself.
    Fine,
    /// Somebody has to look.
    Page(Page),
}

impl Stamp {
    /// Whether an operator is told about this stamp.
    #[must_use]
    pub fn tells(&self, rules: &TimeRules) -> Tells {
        let from = |by: Millis, limit: Millis, page: Page| {
            if by >= limit {
                Tells::Page(page)
            } else {
                Tells::Fine
            }
        };
        let about_the_time = match self.how {
            // Without a majority no entry is committed. That has a page of its own.
            How::Held(Held::TooFewVotersHeard { .. }) => return Tells::Fine,
            How::Clock => Tells::Fine,
            How::SlowedBySteadyClock(by) => from(by, rules.stamp.tell_from, Page::TimeJump),
            How::SlowedByVoters(by) => from(by, rules.stamp.tell_from, Page::TimeUntrusted),
            How::Held(Held::LogIsAhead(by)) => {
                from(by, rules.stamp.behind_is_normal, Page::TimeJump)
            }
            How::Held(Held::OwnClock(_) | Held::SteadyClockWentBack) => {
                Tells::Page(Page::TimeUntrusted)
            }
        };
        match (about_the_time, self.agreed) {
            // The entries go on, and somebody waits for a purge or for a new device.
            (Tells::Fine, Passed::Unknown { .. }) => Tells::Page(Page::TimeUntrusted),
            // The voters say so with one of their next heartbeats.
            (Tells::Fine, Passed::Yes | Passed::NotYet) => Tells::Fine,
            (Tells::Page(page), Passed::Yes | Passed::NotYet | Passed::Unknown { .. }) => {
                Tells::Page(page)
            }
        }
    }
}

/// Who should lead, as far as the clocks are concerned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leadership {
    /// This server.
    Keep,
    /// That one: its clock is good, and the one of this server has not been for a while.
    HandOver {
        /// A voter that trusts its clock.
        to: VoterId,
        /// What is wrong here.
        why: Held,
    },
}

/// The line that no stamp may cross.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Line {
    /// The leader has not written an entry yet.
    NotDrawn,
    /// It was at `time` when the steady clock showed `at`. `by` says which clocks it was drawn by.
    From {
        time: WallTime,
        at: SteadyTime,
        by: Whose,
    },
}

/// Since when the time of the group stands still.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Standing {
    No,
    Since { at: SteadyTime, why: Held },
}

/// Makes the stamps of one leader. A server makes a new one each time it takes office, and drops it when it no longer leads.
#[derive(Clone, Debug)]
pub struct Stamper {
    me: VoterId,
    last: LeaderTime,
    line: Line,
    standing: Standing,
    rules: TimeRules,
}

impl Stamper {
    /// For the server `me` that has just taken office. `last` is the latest stamp in its log, also of entries that are not applied yet.
    #[must_use]
    pub const fn taking_office(me: VoterId, last: LeaderTime, rules: TimeRules) -> Stamper {
        Stamper {
            me,
            last,
            line: Line::NotDrawn,
            standing: Standing::No,
            rules,
        }
    }

    /// The latest stamp.
    #[must_use]
    pub const fn last(&self) -> LeaderTime {
        self.last
    }

    /// The stamp of the next entry. `wall` and `now` are read from the two clocks of this server in the same moment. The server enters
    /// its own clock among the `voters` here, so the caller cannot forget it.
    pub fn next(
        &mut self,
        wall: WallTime,
        now: SteadyTime,
        check: &SourceCheck,
        voters: &mut VoterClocks,
    ) -> Stamp {
        let health = check.health(wall, now, &self.rules.sources);
        // A leader that is no longer among the voters leads until its last entry is committed. Then only the others count.
        let _: Noted = voters.note(self.me, VoterSays::of(wall, health), now);
        let how = match self.allowed(wall, now, health, voters) {
            Ok((time, how)) => {
                let stamp = time.whole_secs();
                if stamp >= self.last {
                    self.last = stamp;
                    how
                } else {
                    How::Held(Held::LogIsAhead(
                        WallTime::from_leader(self.last).seen_from(time).size(),
                    ))
                }
            }
            Err(why) => How::Held(why),
        };
        self.standing = match (how, self.standing) {
            (How::Clock | How::SlowedBySteadyClock(_) | How::SlowedByVoters(_), _) => Standing::No,
            (How::Held(why), Standing::No) => Standing::Since { at: now, why },
            (How::Held(why), Standing::Since { at, .. }) => Standing::Since { at, why },
        };
        let agreed = time_has_passed(self.last, voters, now, &self.rules.voters);
        Stamp {
            time: self.last,
            how,
            sure: self.sure(health, how, agreed),
            agreed,
        }
    }

    fn sure(&self, health: ClockHealth, how: How, agreed: Passed) -> Sure {
        let near = match how {
            How::Clock => true,
            How::SlowedBySteadyClock(by) | How::SlowedByVoters(by) => {
                by < self.rules.stamp.tell_from
            }
            How::Held(_) => false,
        };
        match (health, agreed) {
            (ClockHealth::Trusted(_), Passed::Yes) if near => Sure::Agreed,
            (
                ClockHealth::Trusted(_) | ClockHealth::NotCompared(_) | ClockHealth::Untrusted(_),
                Passed::Yes | Passed::NotYet | Passed::Unknown { .. },
            ) => Sure::NotAgreed,
        }
    }

    /// The latest time that the clocks allow now.
    fn allowed(
        &mut self,
        wall: WallTime,
        now: SteadyTime,
        health: ClockHealth,
        voters: &VoterClocks,
    ) -> Result<(WallTime, How), Held> {
        let by = match health {
            ClockHealth::Untrusted(why) => return Err(Held::OwnClock(why)),
            ClockHealth::Trusted(_) => Whose::Compared,
            ClockHealth::NotCompared(_) => Whose::NotWrong,
        };
        let theirs = match voters.majority_clock(Whose::NotWrong, now, &self.rules.voters) {
            MajorityClock::Reached(theirs) => theirs,
            MajorityClock::TooFewHeard { heard, needed } => {
                return Err(Held::TooFewVotersHeard { heard, needed });
            }
        };
        // The clock that counts, and where a new line begins.
        let (wall, start) = match by {
            Whose::Compared => (wall, wall),
            // Else one server that woke up with an old clock would hold the time of the group until the time servers answer again. And a
            // clock that is ahead of the others draws no line: the others may jump as well, and then the line has to hold.
            Whose::NotWrong => (wall.max(theirs), theirs),
        };

        let line = match self.line {
            Line::NotDrawn => wall,
            // The clock fits the signed time now, and the line is one of clocks that nobody had compared. It may be hours behind.
            Line::From {
                by: Whose::NotWrong,
                ..
            } if by == Whose::Compared => wall,
            Line::From { time, at, .. } => match now.since(at) {
                Elapsed::Passed(span) => time.later(self.rules.stamp.pace(span)),
                Elapsed::NotTheSameClock => return Err(Held::SteadyClockWentBack),
            },
        };
        let (mine, how) = if wall <= line {
            // The clock is on the line or below. From here on the line starts at the clock, so a clock that is set back is not
            // outrun by the old line.
            self.line = Line::From {
                time: start,
                at: now,
                by,
            };
            (wall, How::Clock)
        } else {
            (line, How::SlowedBySteadyClock(wall.seen_from(line).size()))
        };

        if theirs < mine {
            return Ok((theirs, How::SlowedByVoters(mine.seen_from(theirs).size())));
        }
        Ok((mine, how))
    }

    /// Whether this server should go on leading. A single voter keeps the lead whatever its clock says: there is no other.
    #[must_use]
    pub fn leadership(&self, now: SteadyTime, voters: &VoterClocks) -> Leadership {
        let (at, why) = match self.standing {
            Standing::Since {
                at,
                why: why @ (Held::OwnClock(_) | Held::SteadyClockWentBack),
            } => (at, why),
            // No other server would see more voters, or a shorter log.
            Standing::No
            | Standing::Since {
                why: Held::TooFewVotersHeard { .. } | Held::LogIsAhead(_),
                ..
            } => return Leadership::Keep,
        };
        let long = match now.since(at) {
            Elapsed::Passed(span) => span >= self.rules.stamp.hand_over_after,
            // The steady clock went back after the stamps stood still. It will not count up to a minute.
            Elapsed::NotTheSameClock => true,
        };
        match voters.other_with_a_clock(self.me, now, &self.rules.voters) {
            Some(to) if long => Leadership::HandOver { to, why },
            Some(_) | None => Leadership::Keep,
        }
    }
}

#[cfg(test)]
#[path = "stamp_test.rs"]
mod stamp_test;
