//! Which files are still on their way while a storage comes back from a copy, and which of them may come back.
//!
//! The rows of all spaces are back with the first entry of the new storage, and the files are written back one by one. That takes hours, and
//! people use the storage in the meantime. So a server that misses an object of a space has two answers:
//!
//! ```text
//!   Friday 09:00   the rows are back: Anna sees her folders
//!          09:05   she opens a picture that comes at 11:00   -> "the storage is coming back, ask again later"
//!          11:30   the leader: all files of her space are back
//!          11:31   she opens one that the copy did not have   -> "it is not there"
//! ```
//!
//! "It is not there" means that a file is gone for good, and a device takes a folder for damaged then. So nobody says it before 11:30.
//!
//! Not all that lies in the copy comes back. The copy keeps files for some weeks after they were deleted, and the rows say what has become of
//! each: what was hidden comes back hidden, with the day until which it is kept. What somebody ordered to erase does not come back at all, and
//! neither does anything of an account that was deleted.

use azlin_erasure::Standing;
use azlin_regbase::{AccountId, LeaderTime, Named, SpaceId};
use azlin_seams::RestoreEpoch;

use super::newest_of_storage;
use super::plan::{behind, first_space};
use crate::dispatch::sync::restore::row_of;
use crate::dispatch::sync::step::{object_row, space_row};
use crate::erase_rows::{kept, standing_of};
use crate::error::StoreError;
use crate::store::RegistryRead;
use crate::sync_rows::{FilesBack, Gone, ObjectAt};

/// Whether the files of a space are all there again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComesBack {
    /// What is not there now is gone, or never was there.
    Whole,
    /// Some may still come out of the copy. Whoever asks for one that is not there asks again later.
    StillComing,
}

/// Whether files of this space are still on their way.
///
/// # Errors
///
/// The rows cannot be read. That is never "they are all there".
///
/// Caller: every server that does not find an object, before it says so, and before a list of objects goes out; the orders about objects.
pub fn all_back(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
    space: &SpaceId,
) -> Result<ComesBack, StoreError> {
    let newest = newest_of_storage(rows)?;
    if newest == RestoreEpoch::ZERO {
        return Ok(ComesBack::Whole);
    }
    let row = row_of(rows, account, space, newest)?;
    Ok(match row.map(|row| row.files) {
        // The restore did not touch a space without a row: somebody made it afterwards.
        None | Some(FilesBack::All) => ComesBack::Whole,
        Some(FilesBack::OnTheWay) => ComesBack::StillComing,
    })
}

/// The spaces of an account whose files are still on their way.
///
/// # Errors
///
/// The rows cannot be read.
///
/// Caller: the leader, when it has written back the files of an account.
pub fn still_coming(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
) -> Result<Vec<SpaceId>, StoreError> {
    let mut coming = Vec::new();
    let mut next = Some(SpaceId::from_bytes([0; 16]));
    while let Some(from) = next {
        let Some(space) = first_space(rows, account, from)? else {
            break;
        };
        if all_back(rows, account, &space)? == ComesBack::StillComing {
            coming.push(space);
        }
        next = behind(space);
    }
    Ok(coming)
}

/// What becomes of a file of the copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Comes {
    /// It comes back as it was.
    There,
    /// It comes back deleted: people can bring it back until its time is over.
    Hidden { since: LeaderTime },
    /// It does not come back.
    Not,
}

/// What becomes of a file that lies in the copy. `hidden`: since when it was deleted, as the copy says. `now` is the time of the entry that would
/// write it.
///
/// The rows decide, and not what the copy says about the file: they are of the moment of the snapshot that the storage began with, and they
/// have heard since who was erased. The copy says what the same snapshot says. When the two contradict each other all the same, the file is
/// hidden rather than shown.
///
/// # Errors
///
/// The rows cannot be read.
///
/// Caller: the entry that writes a file back.
pub fn comes(
    rows: &(impl RegistryRead + ?Sized),
    at: &ObjectAt,
    file: &Named,
    hidden: Option<LeaderTime>,
    now: LeaderTime,
) -> Result<Comes, StoreError> {
    let its_people = match standing_of(rows, at.account)? {
        Standing::NotErased => true,
        // A court wants the files of a space that has a hold on it, also when its account is being deleted.
        Standing::Erasing => kept(rows, at.account, at.space)?.is_some(),
        Standing::SetAside | Standing::Gone => false,
    };
    if !its_people || space_row(rows, &at.account, &at.space)?.is_none() {
        return Ok(Comes::Not);
    }
    let row = object_row(rows, at)?.filter(|row| row.object == *file);
    let by_the_rows = match row.map(|row| row.gone) {
        None | Some(Gone::No) => None,
        Some(Gone::Hidden { since, .. }) => Some(since),
        // Nobody can read it from the order on, and its bytes go when the 48 hours are over. Somebody can still stop the order.
        Some(Gone::Erasing { hidden, .. }) => Some(hidden.map_or(now, |(since, _)| since)),
        Some(Gone::Purged { .. } | Gone::Erased { .. }) => return Ok(Comes::Not),
    };
    Ok(match hidden.or(by_the_rows) {
        None => Comes::There,
        Some(since) => Comes::Hidden { since },
    })
}

#[cfg(test)]
#[path = "coming_test.rs"]
mod tests;
