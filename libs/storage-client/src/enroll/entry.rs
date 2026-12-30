//! The next entry of a team log, and what the log says about it afterwards.

use azlin_regbase::{Fits, Place, ReadList};
use azlin_seams::{Hash48, Span, Stamp};
use azlin_teamlog::{DecodedEntry, Op, Signer, TeamState};

/// Why there is no next entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoEntry {
    /// The log has no first entry. Only the device that opens the account writes that one.
    #[error("the account has no log yet")]
    Empty,
    /// Every number is used.
    #[error("the log of the account is full")]
    Full,
    /// This device is not in the log, or it was taken out.
    #[error("this device is not in the account any more")]
    NotIn,
}

/// The entry that comes after everything that was read.
pub(super) fn next_entry(
    log: &TeamState,
    signer: Signer,
    at: Stamp,
    op: Op,
) -> Result<DecodedEntry, NoEntry> {
    let head = log.head().ok_or(NoEntry::Empty)?;
    Ok(DecodedEntry {
        account: log.account(),
        seq: log.tip().next_seq().ok_or(NoEntry::Full)?,
        prev: head.hash,
        at,
        epoch: log.tip().epoch(),
        signer,
        op,
    })
}

/// Whether an entry that this device sent is in the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    /// It was read back, under a head that the servers signed. Now the screen says "locked".
    InTheLog,
    /// Not read so far. The screen says "the server has not confirmed it".
    NotYet,
    /// Another entry stands at its place, or the server named one that this device did not send. The server is
    /// wrong or was broken into, and the phone is not locked.
    NotThere,
}

/// What the log says about the entry `mine` that a server says it took at `said`.
///
/// `read` is what this device has read of the log. It holds only entries that stand under a signed head: an entry that
/// a server merely answers with is not in it.
#[must_use]
pub fn shown(mine: &Hash48, said: &Place, read: &impl ReadList) -> Shown {
    if said.hash != *mine {
        return Shown::NotThere;
    }
    match said.fits(read) {
        Fits::Same => Shown::InTheLog,
        Fits::NotReadYet | Fits::NotKnown => Shown::NotYet,
        Fits::OtherHash | Fits::LostWithRestore => Shown::NotThere,
    }
}

/// How long an entry may take from the device into the log before the person is told.
pub const IN_TIME: Span = Span::minutes(10);

/// When an entry came into the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrived {
    InTime,
    /// So much later. What the phone signed in between counts, and the screen says so.
    Late(Span),
}

/// Compares the time at which a device sent a removal with the time that the servers wrote beside it.
///
/// Example: Anna locks her phone at 14:02, and the log says 16:30. For two and a half hours somebody kept her order
/// back, and whoever has the phone could work. Both times are the servers' signed time, so a wrong clock on the wall
/// changes nothing.
#[must_use]
pub fn arrived(sent: Stamp, stamped: Stamp) -> Arrived {
    match stamped.elapsed_since(sent) {
        Some(late) if late > IN_TIME => Arrived::Late(late),
        Some(_) | None => Arrived::InTime,
    }
}
