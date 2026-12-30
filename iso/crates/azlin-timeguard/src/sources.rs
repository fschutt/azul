//! Is the clock of this server right? (planning/architecture.md section 2.4 "nodes set their clocks by NTP from several pools and check
//! them against signed Roughtime answers from at least three independent operators; the time is the median").
//!
//! A server sets its clock by NTP. NTP answers are not signed, so somebody on the way can change all of them at once. That is why the
//! judge is another protocol: Roughtime, whose answers are signed ([`crate::roughtime`]). [`assess_sources`] takes the answers of one
//! round:
//!
//! - each operator has one voice, however many servers it runs;
//! - the time is the one in the middle (the median), so one operator that lies does not move it;
//! - more than half of the operators have to fit that time, otherwise there is no time at all.
//!
//! NTP pools have no voice here. Whether they fit is in the report, because pools that do not fit are how a wrong clock begins.
//!
//! A round of questions is made every half hour or so. In between the steady clock carries the result on: [`SourceCheck::health`]
//! compares the clock with "the signed time of the last round, plus the time that has passed since". So a clock that jumps is noticed
//! at the next question and not at the next round.
//!
//! Example: four operators say 12:00:00, 12:00:01, 12:00:01 and tomorrow. The time is 12:00:01, the fourth is named in the report. If
//! the clock of the server shows 12:00:20, it is not used until it is set again.

use std::collections::BTreeMap;

use azlin_proto::units::Millis;

use crate::clock::{Elapsed, Offset, SteadyTime, WallTime};
use crate::rules::{not_zero, RuleFault};

/// The number of an operator in the server list: the company or person who runs servers. Two servers of one operator are one voice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OperatorId(u16);

impl OperatorId {
    /// The operator with this number.
    #[must_use]
    pub const fn new(number: u16) -> OperatorId {
        OperatorId(number)
    }

    /// The number.
    #[must_use]
    pub const fn get(self) -> u16 {
        self.0
    }
}

/// The number of a time server in the server list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SourceId(u16);

impl SourceId {
    /// The server with this number.
    #[must_use]
    pub const fn new(number: u16) -> SourceId {
        SourceId(number)
    }

    /// The number.
    #[must_use]
    pub const fn get(self) -> u16 {
        self.0
    }
}

/// How a time server answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceKind {
    /// Not signed: it tells whether the pools fit, and has no voice.
    Ntp,
    /// Signed, and the signature was checked.
    Roughtime,
}

/// One answer of one time server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceReading {
    /// Which server.
    pub source: SourceId,
    /// How it answered.
    pub kind: SourceKind,
    /// Who runs it.
    pub operator: OperatorId,
    /// The time it says.
    pub time: WallTime,
    /// How exact it says it is, and half of the time that the answer was on its way.
    pub radius: Millis,
    /// When this server had the answer, by its steady clock.
    pub read_at: SteadyTime,
}

/// At most so many answers are looked at in one round.
pub const MAX_READINGS: usize = 64;

/// The limits of the check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceRules {
    operators: usize,
    pools: usize,
    offset: Millis,
    radius: Millis,
    reading_lasts: Millis,
    check_lasts: Millis,
}

impl SourceRules {
    /// The numbers of section 2.4: three operators, two pools, ten seconds (est.). An answer that is less exact than ten seconds does
    /// not count. The answers of one round lie at most a minute apart. A round is good for a day (est.): an ordinary quartz is then
    /// off by four seconds, which is still inside the ten.
    pub const PLAN: SourceRules = SourceRules {
        operators: 3,
        pools: 2,
        offset: Millis::new(10_000),
        radius: Millis::new(10_000),
        reading_lasts: Millis::new(60_000),
        check_lasts: Millis::new(86_400_000),
    };

    /// Other limits, for a test cluster. A zero is refused.
    pub fn new(
        operators: usize,
        pools: usize,
        offset: Millis,
        radius: Millis,
        reading_lasts: Millis,
        check_lasts: Millis,
    ) -> Result<SourceRules, RuleFault> {
        not_zero("operators", u64::try_from(operators).unwrap_or(u64::MAX))?;
        not_zero("pools", u64::try_from(pools).unwrap_or(u64::MAX))?;
        not_zero("offset", offset.get())?;
        not_zero("radius", radius.get())?;
        not_zero("reading_lasts", reading_lasts.get())?;
        not_zero("check_lasts", check_lasts.get())?;
        if reading_lasts >= check_lasts {
            return Err(RuleFault::Order {
                small: "reading_lasts",
                large: "check_lasts",
            });
        }
        Ok(SourceRules {
            operators,
            pools,
            offset,
            radius,
            reading_lasts,
            check_lasts,
        })
    }

    /// How far a clock may be from the signed time.
    #[must_use]
    pub const fn offset(&self) -> Millis {
        self.offset
    }

    /// How long an answer counts as an answer of this round.
    #[must_use]
    pub const fn reading_lasts(&self) -> Millis {
        self.reading_lasts
    }
}

/// Why a round has no time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoTime {
    /// There was no round yet.
    #[error("no time server was asked yet")]
    NotAsked,
    /// Fewer operators answered than the rule asks for.
    #[error("{heard} operators of signed time answered, {needed} are needed")]
    TooFewOperators {
        /// How many operators answered.
        heard: usize,
        /// How many have to.
        needed: usize,
    },
    /// Half of the operators or fewer fit the time in the middle.
    #[error("the signed time servers contradict each other")]
    SourcesDisagree,
    /// More answers than [`MAX_READINGS`]. It is a fault of the program that asked.
    #[error("too many answers in one round")]
    TooManyReadings,
}

/// What a round says about the time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourcesSay {
    /// The time in the middle, at the moment of the check.
    Time(WallTime),
    /// There is none.
    Unknown(NoTime),
}

/// Whether the NTP pools fit the signed time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoolsSay {
    /// Enough of them do.
    Fit,
    /// Too few answered, or too few of those who answered fit. The clock is still judged by the signed time.
    TooFew {
        /// How many fit.
        fit: usize,
    },
}

/// The result of a round.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceCheck {
    at: SteadyTime,
    says: SourcesSay,
    pools: PoolsSay,
    outliers: Vec<SourceId>,
}

/// Why the clock of this server is not known to be right.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum UntrustedWhy {
    /// The last round had no time.
    #[error("{0}")]
    NoTime(NoTime),
    /// The last good round is too long ago.
    #[error("the last answers of the signed time servers are too old")]
    CheckIsOld,
    /// The clock is too far from the signed time.
    #[error("the clock is {} seconds from the signed time", .0.size().whole_secs().get())]
    TooFarOff(Offset),
    /// The round was made by a program that counted otherwise.
    #[error("the last answers are from before a restart")]
    NotTheSameClock,
}

/// Whether the clock of this server can be used.
///
/// "Not known" is another thing than "wrong". Example: a firewall drops the packets of the time servers. The clock is right, and nobody can
/// say so. The files that Anna saves still get the time of this clock. But no deleted file is purged by it, and no waiting time ends by
/// it, until the time servers can be asked again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClockHealth {
    /// It is close to the signed time.
    Trusted(Offset),
    /// There is no signed time to hold it against.
    NotCompared(UntrustedWhy),
    /// It is wrong, or the time servers contradict each other. It is used for no decision.
    Untrusted(UntrustedWhy),
}

/// What the signed time is now, carried on from the last round.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignedNow {
    /// So late is it.
    Time(WallTime),
    /// That is not known.
    Unknown(UntrustedWhy),
}

impl SourceCheck {
    /// Before the first round. No clock is compared with it.
    #[must_use]
    pub const fn not_asked() -> SourceCheck {
        SourceCheck {
            at: SteadyTime::after_start(Millis::ZERO),
            says: SourcesSay::Unknown(NoTime::NotAsked),
            pools: PoolsSay::TooFew { fit: 0 },
            outliers: Vec::new(),
        }
    }

    /// When the round was judged.
    #[must_use]
    pub const fn at(&self) -> SteadyTime {
        self.at
    }

    /// What it says.
    #[must_use]
    pub const fn says(&self) -> SourcesSay {
        self.says
    }

    /// Whether the NTP pools fit.
    #[must_use]
    pub const fn pools(&self) -> PoolsSay {
        self.pools
    }

    /// The servers whose answer did not fit or could not be used, for the status page.
    #[must_use]
    pub fn outliers(&self) -> &[SourceId] {
        &self.outliers
    }

    /// The signed time at `now`: the time of the round and what has passed since.
    #[must_use]
    pub fn time_at(&self, now: SteadyTime, rules: &SourceRules) -> SignedNow {
        let time = match self.says {
            SourcesSay::Time(time) => time,
            SourcesSay::Unknown(why) => return SignedNow::Unknown(UntrustedWhy::NoTime(why)),
        };
        match now.since(self.at) {
            Elapsed::NotTheSameClock => SignedNow::Unknown(UntrustedWhy::NotTheSameClock),
            Elapsed::Passed(span) if span > rules.check_lasts => {
                SignedNow::Unknown(UntrustedWhy::CheckIsOld)
            }
            Elapsed::Passed(span) => SignedNow::Time(time.later(span)),
        }
    }

    /// Whether a clock that shows `wall` at `now` can be used.
    #[must_use]
    pub fn health(&self, wall: WallTime, now: SteadyTime, rules: &SourceRules) -> ClockHealth {
        match self.time_at(now, rules) {
            SignedNow::Unknown(why) => match why {
                UntrustedWhy::NoTime(NoTime::SourcesDisagree) | UntrustedWhy::TooFarOff(_) => {
                    ClockHealth::Untrusted(why)
                }
                UntrustedWhy::NoTime(
                    NoTime::NotAsked | NoTime::TooFewOperators { .. } | NoTime::TooManyReadings,
                )
                | UntrustedWhy::CheckIsOld
                | UntrustedWhy::NotTheSameClock => ClockHealth::NotCompared(why),
            },
            SignedNow::Time(signed) => {
                let offset = wall.seen_from(signed);
                if offset.size() > rules.offset {
                    ClockHealth::Untrusted(UntrustedWhy::TooFarOff(offset))
                } else {
                    ClockHealth::Trusted(offset)
                }
            }
        }
    }

    /// Which result counts after another round. A new time does. Answers that contradict each other do as well: that is news. When too
    /// few answered, the last result stays until it is too old, because the way to the servers can be broken for an hour.
    #[must_use]
    pub fn followed_by(self, next: SourceCheck) -> SourceCheck {
        match (self.says, next.says) {
            (_, SourcesSay::Time(_))
            | (_, SourcesSay::Unknown(NoTime::SourcesDisagree | NoTime::TooManyReadings)) => next,
            (
                SourcesSay::Time(_),
                SourcesSay::Unknown(NoTime::NotAsked | NoTime::TooFewOperators { .. }),
            ) => self,
            (
                SourcesSay::Unknown(_),
                SourcesSay::Unknown(NoTime::NotAsked | NoTime::TooFewOperators { .. }),
            ) => next,
        }
    }
}

/// An answer carried on to the moment of the check.
#[derive(Clone, Copy)]
struct Voice {
    source: SourceId,
    time: WallTime,
    radius: Millis,
}

impl Voice {
    /// Whether two answers can both be right: the times that they allow overlap.
    fn fits(&self, other: &Voice) -> bool {
        self.time.seen_from(other.time).size() <= self.radius.saturating_add(other.radius)
    }
}

/// The one in the middle by time, and of an even number the earlier of the two in the middle.
fn middle(mut voices: Vec<Voice>) -> Option<Voice> {
    voices.sort_by_key(|voice| (voice.time, voice.source));
    let at = voices.len().checked_sub(1)? / 2;
    voices.get(at).copied()
}

/// Judges the answers of one round at the moment `now`.
#[must_use]
pub fn assess_sources(
    readings: &[SourceReading],
    now: SteadyTime,
    rules: &SourceRules,
) -> SourceCheck {
    let without = |why: NoTime, outliers: Vec<SourceId>| SourceCheck {
        at: now,
        says: SourcesSay::Unknown(why),
        pools: PoolsSay::TooFew { fit: 0 },
        outliers,
    };
    if readings.len() > MAX_READINGS {
        return without(NoTime::TooManyReadings, Vec::new());
    }
    let mut outliers = Vec::new();
    let mut signed: BTreeMap<OperatorId, Vec<Voice>> = BTreeMap::new();
    let mut pools: Vec<(OperatorId, Voice)> = Vec::new();
    for reading in readings {
        let age = match now.since(reading.read_at) {
            Elapsed::Passed(age) if age <= rules.reading_lasts => age,
            Elapsed::Passed(_) | Elapsed::NotTheSameClock => {
                outliers.push(reading.source);
                continue;
            }
        };
        if reading.radius > rules.radius {
            outliers.push(reading.source);
            continue;
        }
        let voice = Voice {
            source: reading.source,
            time: reading.time.later(age),
            radius: reading.radius,
        };
        match reading.kind {
            SourceKind::Roughtime => signed.entry(reading.operator).or_default().push(voice),
            SourceKind::Ntp => pools.push((reading.operator, voice)),
        }
    }

    let voices: Vec<Voice> = signed
        .values()
        .filter_map(|of_one| middle(of_one.clone()))
        .collect();
    if voices.len() < rules.operators {
        return without(
            NoTime::TooFewOperators {
                heard: voices.len(),
                needed: rules.operators,
            },
            outliers,
        );
    }
    let Some(time) = middle(voices.clone()) else {
        return without(
            NoTime::TooFewOperators {
                heard: 0,
                needed: rules.operators,
            },
            outliers,
        );
    };
    outliers.extend(
        signed
            .values()
            .flatten()
            .filter(|voice| !voice.fits(&time))
            .map(|voice| voice.source),
    );
    let fitting = voices.iter().filter(|voice| voice.fits(&time)).count();
    if fitting <= voices.len() / 2 {
        return without(NoTime::SourcesDisagree, outliers);
    }

    let mut fit: Vec<OperatorId> = Vec::new();
    for (operator, voice) in &pools {
        if !voice.fits(&time) {
            outliers.push(voice.source);
        } else if !fit.contains(operator) {
            fit.push(*operator);
        }
    }
    let pools = if fit.len() >= rules.pools {
        PoolsSay::Fit
    } else {
        PoolsSay::TooFew { fit: fit.len() }
    };
    SourceCheck {
        at: now,
        says: SourcesSay::Time(time.time),
        pools,
        outliers,
    }
}

#[cfg(test)]
#[path = "sources_test.rs"]
mod sources_test;
