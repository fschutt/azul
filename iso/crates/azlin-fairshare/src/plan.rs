//! What was decided for the next second.

use std::collections::BTreeMap;
use std::num::NonZeroU64;

use azlin_proto::units::Throughput;

/// The two ways of a line are shared separately: a server can be full of downloads while an upload has all the room.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Direction {
    /// From the server to the customer.
    Download,
    /// From the customer to the server.
    Upload,
}

/// How fast an account may go in one direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pace {
    /// As fast as it can.
    Free,
    AtMost(SlowRate),
}

/// The rate of an account that is slowed, in bytes per second. It is never 0: whoever is slowed goes on, and with a rate of
/// 0 he would wait for ever.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SlowRate(NonZeroU64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a rate of 0 is a stop, and whoever is slowed goes on")]
pub struct Standstill;

impl SlowRate {
    pub const fn new(rate: Throughput) -> Result<SlowRate, Standstill> {
        match NonZeroU64::new(rate.get()) {
            Some(rate) => Ok(SlowRate(rate)),
            None => Err(Standstill),
        }
    }

    /// For the numbers that stand in the code. A 0 counts as 1.
    pub(crate) const fn fixed(rate: Throughput) -> SlowRate {
        match NonZeroU64::new(rate.get()) {
            Some(rate) => SlowRate(rate),
            None => SlowRate(NonZeroU64::MIN),
        }
    }

    #[must_use]
    pub const fn get(self) -> u64 {
        self.0.get()
    }

    /// `rate`, or this one when `rate` is lower.
    pub(crate) fn or_faster(self, rate: Throughput) -> SlowRate {
        match SlowRate::new(rate) {
            Ok(rate) => rate.max(self),
            Err(Standstill) => self,
        }
    }
}

/// How one direction of the line stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// There is room, nobody is slowed.
    Room,
    /// It is full, and whoever is above his part is slowed.
    Full,
    /// The counter of the line could not be read. What was decided before still holds, for everybody and for as long as this
    /// lasts: an account that was slowed at noon is still slow in the evening, also when the line is empty by then. So whoever
    /// runs this tells the operator when it goes on ([`crate::Stats`] counts it).
    NotKnown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grant {
    pub download: Pace,
    pub upload: Pace,
}

impl Grant {
    pub const FREE: Grant = Grant {
        download: Pace::Free,
        upload: Pace::Free,
    };

    #[must_use]
    pub const fn to(self, direction: Direction) -> Pace {
        match direction {
            Direction::Download => self.download,
            Direction::Upload => self.upload,
        }
    }

    pub(crate) fn set(&mut self, direction: Direction, pace: Pace) {
        match direction {
            Direction::Download => self.download = pace,
            Direction::Upload => self.upload = pace,
        }
    }

    pub(crate) fn is_free(self) -> bool {
        self == Grant::FREE
    }
}

/// The decision for all accounts. Only those that are slowed stand in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan<K: Ord> {
    pub download: Standing,
    pub upload: Standing,
    pub slowed: BTreeMap<K, Grant>,
}

impl<K: Ord> Plan<K> {
    /// Before the first decision nobody is slowed.
    #[must_use]
    pub const fn free() -> Plan<K> {
        Plan {
            download: Standing::Room,
            upload: Standing::Room,
            slowed: BTreeMap::new(),
        }
    }

    #[must_use]
    pub fn pace(&self, account: &K, direction: Direction) -> Pace {
        match self.slowed.get(account) {
            Some(grant) => grant.to(direction),
            None => Pace::Free,
        }
    }
}
