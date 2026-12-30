//! Which parts of two lists of spaces are not the same.
//!
//! A device that was away for a year has 3,000 spaces, and the node cannot say which of them have changed. Reading
//! 3,000 heads would do. It is cheaper to compare hashes over parts of the list: the device sends 256 of
//! them, the node says which parts differ, and the device asks again about these, in smaller parts.
//!
//! The 64 bytes that only the two ends of the connection know go into each hash. Otherwise somebody who shares some hundred
//! spaces with a person could choose the numbers of their heads so that a change in another space does not show.

use azlin_regbase::SpaceId;
use azlin_wire::ids::HeadNumber;
use azlin_wire::verbs::{SpaceRange, SpaceSpan};

use crate::s3d::native::between::ExporterValue;

/// What the node has read of its own list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Own {
    /// All spaces that the person may read, each once and in the order of their ids. A space without a head has
    /// the number `None`.
    Read(Vec<(SpaceId, Option<HeadNumber>)>),
    /// It could not be read.
    NotRead,
}

/// The parts that are not the same on both sides. A part that this node could not compare is one of them: the device
/// then reads a little too much, and never takes a change for "all the same".
#[must_use]
pub fn differ(connection: &ExporterValue, ranges: &[SpaceRange], own: &Own) -> Vec<SpaceSpan> {
    let same = |range: &SpaceRange| match own {
        Own::NotRead => false,
        Own::Read(spaces) => {
            let from = spaces.partition_point(|(space, _)| *space < range.from);
            let to = spaces.partition_point(|(space, _)| *space <= range.to);
            // a range that ends before it begins has no part of the list, so nobody knows what was meant
            let part = spaces.get(from..to);
            part.is_some_and(|part| {
                SpaceRange::fingerprint_of(connection, part.iter().copied()) == range.fingerprint
            })
        }
    };
    ranges
        .iter()
        .filter(|range| !same(range))
        .map(|range| SpaceSpan {
            from: range.from,
            to: range.to,
        })
        .collect()
}

#[cfg(test)]
#[path = "compare_test.rs"]
mod tests;
