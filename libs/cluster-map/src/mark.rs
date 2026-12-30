//! Which map is meant: its number **and** its hash.
//!
//! The number alone does not say it. Two operators can sign two different maps with the number 7 at the same time. A server that holds
//! one of them and hears "7" would believe that both have the same map, and each would look for a piece on other disks. So whoever names
//! a map in a message, in a receipt or in a file gives a [`MapMark`].

use std::cmp::Ordering;
use std::fmt;
use std::num::NonZeroU64;

use serde::{Deserialize, Serialize};

use crate::names::MapHash;
use crate::open::Opened;
use crate::sign::{MapMemory, MapRow};

/// The number of a signed map. The first one is 1, and each new map has the next one. "No map yet" is a case of an enum where it is
/// possible, and never the number 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MapEpoch(NonZeroU64);

impl MapEpoch {
    pub const FIRST: MapEpoch = MapEpoch(NonZeroU64::MIN);

    /// None for 0.
    #[must_use]
    pub const fn new(number: u64) -> Option<MapEpoch> {
        match NonZeroU64::new(number) {
            Some(number) => Some(MapEpoch(number)),
            None => None,
        }
    }

    #[must_use]
    pub const fn of(number: NonZeroU64) -> MapEpoch {
        MapEpoch(number)
    }

    #[must_use]
    pub const fn get(self) -> u64 {
        self.0.get()
    }

    #[must_use]
    pub const fn non_zero(self) -> NonZeroU64 {
        self.0
    }

    /// The one after this. After the last there is none: the numbers do not begin again.
    #[must_use]
    pub const fn next(self) -> Option<MapEpoch> {
        match self.0.checked_add(1) {
            Some(number) => Some(MapEpoch(number)),
            None => None,
        }
    }
}

impl fmt::Display for MapEpoch {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, out)
    }
}

/// One signed map, named by its number and the hash of its text.
///
/// It has no order on purpose: of two marks with one number and two hashes none is the newer one. [`MapMark::beside`] says what they are to
/// each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "Parts", into = "Parts")]
pub struct MapMark {
    number: MapEpoch,
    hash: MapHash,
}

/// The mark as it is written in a file.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Parts {
    number: MapEpoch,
    hash: MapHash,
}

/// Why something names no map.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NoMark {
    #[error("no map has the number 0")]
    NoNumber,
    /// [`MapHash::NONE`] stands in the first map, in the place of the one before it.
    #[error("48 zeros are the hash of no map")]
    NoHash,
}

/// What a map is to another one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Beside {
    /// The same map.
    Same,
    Older,
    Newer,
    /// Two maps have this number. Waiting does not end that, and neither of them counts more than the other: only the root key says which
    /// one does ([`crate::dispute`]).
    AnotherWithThisNumber,
}

impl MapMark {
    /// # Errors
    /// The hash is that of no map. Whoever has no map says so in another way.
    pub fn new(number: MapEpoch, hash: MapHash) -> Result<MapMark, NoMark> {
        if hash == MapHash::NONE {
            return Err(NoMark::NoHash);
        }
        Ok(MapMark { number, hash })
    }

    /// The mark of the map with this `number`, as it stands in a map or a row.
    fn of(number: u64, hash: MapHash) -> Result<MapMark, NoMark> {
        MapMark::new(MapEpoch::new(number).ok_or(NoMark::NoNumber)?, hash)
    }

    #[must_use]
    pub const fn number(&self) -> MapEpoch {
        self.number
    }

    #[must_use]
    pub const fn hash(&self) -> &MapHash {
        &self.hash
    }

    /// What this map is to `other`. Example: 7 is [`Beside::Older`] beside 8, whatever their hashes are.
    #[must_use]
    pub fn beside(&self, other: &MapMark) -> Beside {
        match self.number.cmp(&other.number) {
            Ordering::Less => Beside::Older,
            Ordering::Greater => Beside::Newer,
            Ordering::Equal if self.hash == other.hash => Beside::Same,
            Ordering::Equal => Beside::AnotherWithThisNumber,
        }
    }
}

/// For a person: `7 (3fa94c01)`, the number and the beginning of the hash.
impl fmt::Display for MapMark {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{} (", self.number)?;
        for byte in self.hash.bytes().iter().take(4) {
            write!(out, "{byte:02x}")?;
        }
        out.write_str(")")
    }
}

impl TryFrom<Parts> for MapMark {
    type Error = NoMark;

    fn try_from(parts: Parts) -> Result<MapMark, NoMark> {
        MapMark::new(parts.number, parts.hash)
    }
}

impl From<MapMark> for Parts {
    fn from(mark: MapMark) -> Parts {
        Parts {
            number: mark.number,
            hash: mark.hash,
        }
    }
}

impl MapRow {
    /// Which map the row holds: the number it says and the hash of its text. Not checked, see [`crate::sign::verify_row`].
    ///
    /// # Errors
    /// The row has the number 0.
    pub fn mark(&self) -> Result<MapMark, NoMark> {
        MapMark::of(self.epoch, self.hash_of_body())
    }
}

impl MapMemory {
    /// Which map this server has taken last.
    ///
    /// # Errors
    /// The file was written by hand: no map that was taken has the number 0 or no hash.
    pub fn mark(&self) -> Result<MapMark, NoMark> {
        MapMark::of(self.epoch, self.hash)
    }
}

impl Opened {
    /// Which map this is.
    ///
    /// # Errors
    /// Never for a map that [`crate::open::open`] gave: a map with the number 0 is not opened.
    pub fn mark(&self) -> Result<MapMark, NoMark> {
        MapMark::of(self.map.epoch, self.hash)
    }
}

#[cfg(test)]
#[path = "mark_test.rs"]
mod tests;
