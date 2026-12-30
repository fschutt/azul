//! What was decided for the next second.

use std::collections::BTreeMap;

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
    AtMost(Throughput),
}

/// How one direction of the line stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// There is room, nobody is slowed.
    Room,
    /// It is full, and whoever is above his part is slowed.
    Full,
    /// The counter of the line could not be read. What was decided before still holds, for everybody.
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
