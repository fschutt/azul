//! What a node asks before it takes a new key of a space.
//!
//! After somebody was taken out a manager makes a new key, and names the last entry of the log that he has seen. Entries after that one
//! count only when their author still had the right to write when the key changed. The node takes the new key when nothing honest is lost
//! by it:
//!
//! - The named entry is in the log.
//! - Whoever moved the head after it may still write in the space. When somebody did who may not any more, his last entry has to be named,
//! or   one after it. He made it while he still had the right, so it is honest work.
//!
//! **The named entry need not be the newest.** In a busy space somebody writes every second, and a key that has to name the newest entry
//! would come too late each time. Example: Anna looks at the log at entry 100 and makes the new key. Until it arrives, Carol has written
//! 101 and 102. Carol is still in the space, so her entries count as well with the new key, and the node takes it.
//!
//! **A key that the node sends back comes through the second time.** From the moment the node knows of a removal it takes no more entry of that person, whatever
//! key it is sealed with. So the entry to name does not move on, and nobody can hold up the new key by writing.

use crate::names::{LogPoint, UpTo};

/// One move of the head of a space, as the node remembers it. The node cannot read the entry. It knows its number and hash from the value
/// of the head, and who sent it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HeadMove {
    /// The entry to which the head points since then.
    pub entry: LogPoint,
    /// Whether whoever sent it may still write in the space, by everything that the node knows now.
    pub writer: MayWrite,
}

/// Whether somebody may write in the space now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MayWrite {
    /// Yes.
    Still,
    /// Not any more: he was taken out, or may only read now.
    NoMore,
}

/// Why a new key has to name another entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
pub enum NameAnother {
    /// The log does not have the named entry.
    #[error("the log of the space does not have the entry {0} that the new key names")]
    NotInTheLog(LogPoint),
    /// This is the last entry of somebody who may not write any more. The new key names it, or a later one.
    #[error("the new key has to name entry {0} or a later one, or honest work would be lost")]
    AtLeast(LogPoint),
}

/// Whether a new key of a space may name `after`.
///
/// `moves` are the moves of the head since the storage was last set back, or since the space was made, in any order. An owner of the log
/// that keeps only the newest ones gives these, and then an entry from before them is [`NameAnother::NotInTheLog`].
///
/// # Errors
///
/// [`NameAnother`]. The manager's device looks at the log again, names the newest entry and signs the key once more.
pub fn may_name(after: &UpTo, moves: &[HeadMove]) -> Result<(), NameAnother> {
    let named = match after {
        UpTo::Nothing => 0,
        UpTo::Entry(point) if moves.iter().any(|moved| moved.entry == *point) => point.number.get(),
        UpTo::Entry(point) => return Err(NameAnother::NotInTheLog(*point)),
    };
    let last_of_those_who_left = moves
        .iter()
        .filter(|moved| moved.writer == MayWrite::NoMore)
        .map(|moved| moved.entry)
        .max_by_key(|entry| entry.number);
    match last_of_those_who_left {
        Some(entry) if entry.number.get() > named => Err(NameAnother::AtLeast(entry)),
        Some(_) | None => Ok(()),
    }
}
