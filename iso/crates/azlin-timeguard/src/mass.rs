//! The last question before many things are deleted (planning/architecture.md section 2.4 "before any mass deletion the leader asks every
//! time source again and compares the answers with the voters' clocks. If they disagree, or the time moved by more than an hour since the
//! last check, the deletion waits and pages the operator").
//!
//! A purge deletes what is older than a date. If the date is wrong, everything is older. [`mass_deletion_gate`] therefore gives a
//! [`MassPermit`] only when five things hold: the time servers were asked just now, the clock of the leader fits their signed time, more
//! than half of the voters fit it, the time of the group is not ahead of it, and since the first check of this leader the time of day has
//! moved as far as the steady clock has.
//!
//! The function that deletes takes the permit as a parameter. No other code can make one:
//!
//! ```compile_fail,E0451
//! use azlin_proto::units::Millis;
//! use azlin_timeguard::{MassKind, MassPermit, SteadyTime};
//!
//! let _ = MassPermit { kind: MassKind::Purge, until: SteadyTime::after_start(Millis::ZERO) };
//! ```
//!
//! The same names compile where a permit is only used:
//!
//! ```
//! use azlin_timeguard::mass::PermitSays;
//! use azlin_timeguard::{MassKind, MassPermit, SteadyTime};
//!
//! fn sweep(permit: &MassPermit, now: SteadyTime) -> bool {
//!     permit.kind() == MassKind::LiveSetSweep && permit.at(now) == PermitSays::Good
//! }
//! # let _ = sweep;
//! ```
//!
//! Example: the clocks of all servers jump three hours ahead together, because the time service of the data center is wrong. The signed
//! answers of three operators do not fit any more. The purge waits, the operator is told, no file is gone.

use azlin_proto::units::Millis;
use azlin_regbase::LeaderTime;

use crate::clock::{Elapsed, Offset, SteadyTime, WallTime};
use crate::rules::{not_zero, RuleFault, TimeRules};
use crate::sources::{ClockHealth, SignedNow, SourceCheck, UntrustedWhy};
use crate::stamp::{Page, Tells};
use crate::voters::VoterClocks;

/// What is about to be deleted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MassKind {
    /// Deleted files whose time to be restored has ended.
    Purge,
    /// Pieces on the disks that no file names any more.
    LiveSetSweep,
    /// A list of deletions that is longer than usual.
    LongDeleteQueue,
    /// All of an account that its owner deleted, or a space of it whose lock has run out (`azlin-erasure`).
    AccountErase,
}

/// The limits of the last question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MassRules {
    jump: Millis,
    permit_lasts: Millis,
    reference_lasts: Millis,
}

impl MassRules {
    /// A jump is more than an hour (section 2.4). A permit is good for ten minutes (est.); a purge that takes longer asks again. The
    /// first check stays the one to compare with for 30 days (est.), so many small jumps are noticed as well as a big one.
    pub const PLAN: MassRules = MassRules {
        jump: Millis::new(3_600_000),
        permit_lasts: Millis::new(600_000),
        reference_lasts: Millis::new(2_592_000_000),
    };

    /// Other limits, for a test cluster. A zero is refused.
    pub fn new(
        jump: Millis,
        permit_lasts: Millis,
        reference_lasts: Millis,
    ) -> Result<MassRules, RuleFault> {
        not_zero("jump", jump.get())?;
        not_zero("permit_lasts", permit_lasts.get())?;
        not_zero("reference_lasts", reference_lasts.get())?;
        if permit_lasts >= reference_lasts {
            return Err(RuleFault::Order {
                small: "permit_lasts",
                large: "reference_lasts",
            });
        }
        Ok(MassRules {
            jump,
            permit_lasts,
            reference_lasts,
        })
    }
}

/// The check that later ones are compared with. The leader keeps it in memory: a steady clock means something in one run only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LastCheck {
    /// This leader has made none yet.
    Never,
    /// The signed time was `time` when the steady clock showed `at`.
    At {
        /// The signed time.
        time: WallTime,
        /// The steady clock.
        at: SteadyTime,
    },
}

/// Why a mass deletion waits. It is asked again at the next tick. Each of them is told to an operator, except [`MassWait::NoEarlierCheck`]
/// and [`MassWait::SourcesNotAskedNow`], which pass by themselves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MassWait {
    /// The time servers were not asked for this deletion. The result of an earlier round does not do. Whoever asks gives the last round
    /// here, and not the one that still counts after it ([`SourceCheck::followed_by`]): else the deletion waits for ever.
    #[error("the time servers were not asked just now")]
    SourcesNotAskedNow,
    /// The clock of the leader is wrong, or there is no signed time to hold it against.
    #[error("the leader does not trust its clock: {0}")]
    Untrusted(UntrustedWhy),
    /// Fewer than half of the voters fit the signed time.
    #[error("{fit} voters fit the signed time, {needed} are needed")]
    VotersDisagree {
        /// How many fit.
        fit: usize,
        /// How many a majority has.
        needed: usize,
    },
    /// The log has a later time than the signed one. What is due by the log may not be due yet.
    #[error("the time of the group is {} seconds ahead", .0.whole_secs().get())]
    GroupTimeIsAhead(Millis),
    /// It is the first check of this leader. The next one has something to compare with.
    #[error("this is the first check of this leader")]
    NoEarlierCheck,
    /// The time of day moved more than an hour further than the steady clock, or less far.
    #[error("the time moved {} seconds more or less than it should have", .0.size().whole_secs().get())]
    TimeJumped(Offset),
}

impl MassWait {
    /// The word in the status document. It stays the same between releases.
    #[must_use]
    pub const fn word(&self) -> &'static str {
        match self {
            MassWait::SourcesNotAskedNow => "sources-not-asked",
            MassWait::Untrusted(_) => "clock-untrusted",
            MassWait::VotersDisagree { .. } => "voters-disagree",
            MassWait::GroupTimeIsAhead(_) => "group-time-ahead",
            MassWait::NoEarlierCheck => "first-check",
            MassWait::TimeJumped(_) => "time-jumped",
        }
    }

    /// What an operator is told.
    #[must_use]
    pub const fn tells(&self) -> Tells {
        match self {
            MassWait::SourcesNotAskedNow | MassWait::NoEarlierCheck => Tells::Fine,
            MassWait::Untrusted(_) | MassWait::VotersDisagree { .. } => {
                Tells::Page(Page::TimeUntrusted)
            }
            MassWait::GroupTimeIsAhead(_) | MassWait::TimeJumped(_) => Tells::Page(Page::TimeJump),
        }
    }
}

/// The right to delete many things of one kind for some minutes. Only [`mass_deletion_gate`] makes it.
#[derive(Debug)]
pub struct MassPermit {
    kind: MassKind,
    until: SteadyTime,
}

azlin_proto::witness!(MassPermit);

/// Whether a permit can still be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermitSays {
    /// It can.
    Good,
    /// It is too old. Ask again.
    TooOld,
}

impl MassPermit {
    /// What it was given for.
    #[must_use]
    pub const fn kind(&self) -> MassKind {
        self.kind
    }

    /// Whether it is good at `now`. The deletion asks before each part of its work.
    #[must_use]
    pub fn at(&self, now: SteadyTime) -> PermitSays {
        if now <= self.until {
            PermitSays::Good
        } else {
            PermitSays::TooOld
        }
    }
}

/// What the leader knows when it asks.
#[derive(Clone, Copy, Debug)]
pub struct MassAsk<'a> {
    /// What is about to be deleted.
    pub kind: MassKind,
    /// The latest stamp of the log. What is due was computed from it.
    pub group_time: LeaderTime,
    /// The clock of the leader.
    pub wall: WallTime,
    /// Its steady clock, read in the same moment.
    pub now: SteadyTime,
    /// The round of questions that was made for this deletion.
    pub check: &'a SourceCheck,
    /// The latest heartbeats, and among them the word of this server from the same moment ([`crate::VoterSays::of`]).
    pub voters: &'a VoterClocks,
    /// The check to compare with.
    pub last: LastCheck,
}

/// The answer, and the check that the next question is compared with.
#[derive(Debug)]
pub struct MassAnswer {
    /// Go on, or wait.
    pub says: Result<MassPermit, MassWait>,
    /// What the leader keeps. After a jump it stays the old one, so the deletion does not go on by itself at the next tick.
    pub keep: LastCheck,
}

/// Whether many things may be deleted now. The same question gives the same answer.
#[must_use]
pub fn mass_deletion_gate(ask: &MassAsk<'_>, rules: &TimeRules) -> MassAnswer {
    let (says, keep) = match signed_time(ask, rules) {
        Ok(signed) => compare(ask, signed, rules),
        Err(wait) => (Err(wait), ask.last),
    };
    MassAnswer { says, keep }
}

/// The signed time of this moment, when the clocks of the leader, the voters and the log all fit it.
fn signed_time(ask: &MassAsk<'_>, rules: &TimeRules) -> Result<WallTime, MassWait> {
    match ask.now.since(ask.check.at()) {
        Elapsed::Passed(age) if age <= rules.sources.reading_lasts() => {}
        Elapsed::Passed(_) | Elapsed::NotTheSameClock => return Err(MassWait::SourcesNotAskedNow),
    }
    match ask.check.health(ask.wall, ask.now, &rules.sources) {
        ClockHealth::Trusted(_) => {}
        ClockHealth::NotCompared(why) | ClockHealth::Untrusted(why) => {
            return Err(MassWait::Untrusted(why));
        }
    }
    let signed = match ask.check.time_at(ask.now, &rules.sources) {
        SignedNow::Time(signed) => signed,
        SignedNow::Unknown(why) => return Err(MassWait::Untrusted(why)),
    };
    let reach = rules.sources.offset();
    let fit = ask.voters.near(signed, reach, ask.now, &rules.voters);
    let needed = ask.voters.majority();
    if fit < needed {
        return Err(MassWait::VotersDisagree { fit, needed });
    }
    match WallTime::from_leader(ask.group_time).seen_from(signed) {
        Offset::Ahead(by) if by > reach => Err(MassWait::GroupTimeIsAhead(by)),
        Offset::Ahead(_) | Offset::Behind(_) => Ok(signed),
    }
}

/// Holds the signed time against the first check of this leader.
fn compare(
    ask: &MassAsk<'_>,
    signed: WallTime,
    rules: &TimeRules,
) -> (Result<MassPermit, MassWait>, LastCheck) {
    let here = LastCheck::At {
        time: signed,
        at: ask.now,
    };
    let LastCheck::At { time, at } = ask.last else {
        return (Err(MassWait::NoEarlierCheck), here);
    };
    let Elapsed::Passed(span) = ask.now.since(at) else {
        // The kept check is of another run of the program.
        return (Err(MassWait::NoEarlierCheck), here);
    };
    let moved = signed.seen_from(time.later(span));
    if moved.size() > rules.mass.jump {
        return (Err(MassWait::TimeJumped(moved)), ask.last);
    }
    let permit = MassPermit {
        kind: ask.kind,
        until: ask.now.later(rules.mass.permit_lasts),
    };
    let keep = if span > rules.mass.reference_lasts {
        here
    } else {
        ask.last
    };
    (Ok(permit), keep)
}

#[cfg(test)]
#[path = "mass_test.rs"]
mod mass_test;
