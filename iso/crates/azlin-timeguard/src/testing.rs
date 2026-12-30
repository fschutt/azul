//! What the tests of this crate share: short names for times, a random stream that can be repeated, and a round of answers.

use azlin_proto::units::Millis;
use azlin_regbase::VoterId;

use crate::clock::{Offset, SteadyTime, WallTime};
use crate::rules::TimeRules;
use crate::sources::{
    assess_sources, OperatorId, SourceCheck, SourceId, SourceKind, SourceReading, SourceRules,
};

/// The rules of the plan.
pub(crate) const RULES: TimeRules = TimeRules::PLAN;

/// Some time in 2026, at the start of a second.
pub(crate) const NOON: WallTime = WallTime::from_millis(Millis::new(1_798_632_000_000));

pub(crate) const SECOND: Millis = Millis::new(1_000);
pub(crate) const MINUTE: Millis = Millis::new(60_000);
pub(crate) const HOUR: Millis = Millis::new(3_600_000);
pub(crate) const DAY: Millis = Millis::new(86_400_000);

pub(crate) const fn ms(count: u64) -> Millis {
    Millis::new(count)
}

pub(crate) const fn steady(count: u64) -> SteadyTime {
    SteadyTime::after_start(Millis::new(count))
}

pub(crate) const fn voter(number: u64) -> VoterId {
    VoterId::new(number)
}

pub(crate) fn voters(count: u64) -> Vec<VoterId> {
    (1..=count).map(VoterId::new).collect()
}

pub(crate) const fn ahead(by: Millis) -> Offset {
    Offset::Ahead(by)
}

pub(crate) const fn behind(by: Millis) -> Offset {
    Offset::Behind(by)
}

/// A signed answer of operator `operator` that says `time`, exact to three seconds.
pub(crate) fn signed(operator: u16, time: WallTime, read_at: SteadyTime) -> SourceReading {
    SourceReading {
        source: SourceId::new(operator),
        kind: SourceKind::Roughtime,
        operator: OperatorId::new(operator),
        time,
        radius: Millis::new(3_000),
        read_at,
    }
}

/// An NTP answer, exact to a twentieth of a second.
pub(crate) fn pool(number: u16, time: WallTime, read_at: SteadyTime) -> SourceReading {
    SourceReading {
        source: SourceId::new(100 + number),
        kind: SourceKind::Ntp,
        operator: OperatorId::new(100 + number),
        time,
        radius: Millis::new(50),
        read_at,
    }
}

/// Three honest operators and two honest pools at `time`.
pub(crate) fn good_round(time: WallTime, now: SteadyTime) -> SourceCheck {
    let answers = [
        signed(1, time, now),
        signed(2, time, now),
        signed(3, time, now),
        pool(1, time, now),
        pool(2, time, now),
    ];
    assess_sources(&answers, now, &SourceRules::PLAN)
}

/// A random stream that is the same for the same seed (xorshift64*).
pub(crate) struct Dice(u64);

impl Dice {
    pub(crate) fn new(seed: u64) -> Dice {
        Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }

    pub(crate) fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    /// A number below `end`.
    pub(crate) fn below(&mut self, end: u64) -> u64 {
        self.next() % end
    }
}
