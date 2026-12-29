//! What a node asks before it takes a new key of a space.
//!
//! After somebody was taken out a manager makes a new key, and names the last entry of the log that he has seen. Entries after that one
//! count only when their author still had the right to write when the key changed. The node takes the new key when nothing honest is lost
//! by it:
//!
//! - The named entry is in the log, or an earlier key of the space named it.
//! - Whoever moved the head after it may still write in the space. When somebody did who may not any more, his last entry has to be named,
//!   or one after it. He made it while he still had the right, so it is honest work.
//!
//! **The named entry need not be the newest.** In a busy space somebody writes every second, and a key that has to name the newest entry
//! would come too late each time. Example: Anna looks at the log at entry 100 and makes the new key. Until it arrives, Carol has written
//! 101 and 102. Carol is still in the space, so her entries count as well with the new key, and the node takes it.
//!
//! **A key that the node sends back comes through the second time.** From the moment the node knows of a removal it takes no more entry of
//! that person, whatever key it is sealed with. So the entry to name does not move on, and nobody can hold up the new key by writing.
//!
//! **After a restore the newest key can name an entry that is gone.** Example: key 2 names entry 100. The server burns down, and the copy
//! ends with entry 90. No later key may name an entry before 100, and there is none after it until somebody writes. So key 3 names entry
//! 100 once more. That loses nothing: the entries up to 90 count as before, and those after the restore have higher numbers than 100.

use crate::names::{LogPoint, UpTo};
use crate::space::KeyChange;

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
    /// The log does not have the named entry, and no earlier key named it.
    #[error("the log of the space does not have the entry {0} that the new key names")]
    NotInTheLog(LogPoint),
    /// This is the last entry of somebody who may not write any more. The new key names it, or a later one.
    #[error("the new key has to name entry {0} or a later one, or honest work would be lost")]
    AtLeast(LogPoint),
}

/// Whether a new key of a space may name `after`.
///
/// `keys` are the new keys of the space so far (`SpaceState::key_changes` of `azlin-spaces`). `moves` are the moves of the head since the
/// storage was last set back, or since the space was made, in any order. A node that keeps only the newest ones gives these, and then an
/// entry from before them is [`NameAnother::NotInTheLog`].
///
/// That a key names nothing older than the key before it is asked elsewhere, by the check of the member list (`azlin_spaces::admit`).
///
/// # Errors
///
/// [`NameAnother`]. The manager's device looks at the log again, names the newest entry and signs the key once more.
pub fn may_name(after: &UpTo, keys: &[KeyChange], moves: &[HeadMove]) -> Result<(), NameAnother> {
    let named = match after {
        UpTo::Nothing => 0,
        UpTo::Entry(point) => {
            let in_the_log = moves.iter().any(|moved| moved.entry == *point);
            let named_before = keys.iter().any(|key| key.after == *after);
            if !in_the_log && !named_before {
                return Err(NameAnother::NotInTheLog(*point));
            }
            point.number.get()
        }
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
