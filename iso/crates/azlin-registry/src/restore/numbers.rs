//! The numbers of a restore: its own, and those of the heads after it.

use azlin_regbase::LeaderTime;
use azlin_seams::{RestoreEpoch, Span};
use azlin_space_log::{EntryNumber, MOST_LEFT_OUT};
use azlin_wire::ids::HeadNumber;

/// The highest number of a restore. The number of a record in a log is the number of the restore times 2^32 and then its place, so there is room
/// for this much. As a time it is the year 2106.
pub const NUMBER_MOST: RestoreEpoch = RestoreEpoch::new(0xffff_ffff);

/// How far two clocks may be apart when a restore gets its number.
pub const CLOCKS_APART_MOST: Span = Span::minutes(10);

/// The number of a restore: the time in seconds since 1970, and at least one above the highest number that anybody knows.
///
/// Example: a copy of Monday is brought back on Friday, and again on Saturday, because the new server broke too. The copy knows nothing of
/// Friday. With "one more than the copy knows" both restores would have the number 1, and a laptop that followed the first would take the second
/// for the same one. The time tells them apart. `highest` is for a clock that was set back: it is the highest number that the copy, the storage
/// or the computer of the operator remembers.
///
/// `None`: there is no higher number up to [`NUMBER_MOST`].
#[must_use]
pub fn next(now: LeaderTime, highest: RestoreEpoch) -> Option<RestoreEpoch> {
    let by_the_clock = RestoreEpoch::new(now.as_secs());
    let next = if by_the_clock > highest {
        Some(by_the_clock)
    } else {
        highest.next()
    };
    next.filter(|next| *next <= NUMBER_MOST)
}

/// Whether two clocks are close enough. A clock that runs a year ahead would take all numbers of a year away, and the group could not write a
/// time before them.
#[must_use]
pub fn clocks_agree(one: LeaderTime, other: LeaderTime) -> bool {
    one.as_secs().abs_diff(other.as_secs()) <= CLOCKS_APART_MOST.as_secs()
}

/// The number of the head that a restore makes.
///
/// `last` is the number of the newest head in the copy, and `entry` that of the entry to which it points: after an earlier restore the two
/// differ. `named` is the highest entry that the member list names beside a new key. An entry behind that place is refused unless it is written
/// with the new key, so the numbers go on above it.
///
/// `None`: the numbers would leave out more than a device accepts, so no device would follow this head.
#[must_use]
pub fn head_after(
    last: HeadNumber,
    entry: EntryNumber,
    named: Option<EntryNumber>,
) -> Option<HeadNumber> {
    let above = match named {
        Some(named) => last.get().max(named.get()),
        None => last.get(),
    };
    let number = above.checked_add(1)?;
    let left_out = number.checked_sub(entry.get())?;
    if left_out > MOST_LEFT_OUT {
        return None;
    }
    HeadNumber::new(number)
}

#[cfg(test)]
#[path = "numbers_test.rs"]
mod tests;
