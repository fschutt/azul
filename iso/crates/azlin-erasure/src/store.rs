//! What this crate needs of the registry.
//!
//! The registry implements [`Store`] over its tables. All calls of one step belong to one entry of the metadata log, and their changes are
//! written together or not at all. The answers may depend on the stored rows only, so that all servers do the same.

use azlin_regbase::{AccountId, LeaderTime, SpaceId};
use azlin_teamlog::EntitlementVersion;

use crate::journal::Erased;
use crate::parts::Part;
use crate::spaces::{Hold, Kept, LockPage, Mark};
use crate::steps::Erasing;

/// What an account is, by its own row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountIs {
    /// It is not being deleted.
    InUse,
    /// It is closed by an operator, for example by order of a court. Then it stays as it is, whoever asked for its deletion.
    Banned,
    /// Its owner asked for its deletion, and the 14 days of the registry are over.
    Deleting,
}

/// The row of an account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountNow {
    /// There is no such row.
    Missing,
    /// There is one.
    There {
        /// What it says.
        is: AccountIs,
        /// The version of the last paper about its payment.
        paper: EntitlementVersion,
    },
}

/// Whether rows of a part are left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Left {
    /// The part is gone.
    None,
    /// There are more.
    Some,
}

/// What [`Store::take`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Took {
    /// How many rows it took.
    pub rows: u32,
    /// Whether there are more.
    pub left: Left,
}

/// The registry, as far as an erased account needs it.
///
/// Seam: the registry implements it over the changes of one entry of the metadata log.
pub trait Store {
    /// Why a read or a write failed. The entry then changes no row.
    type Fault;

    /// What the row of the account says at `now`. A ban counts before everything else.
    ///
    /// # Errors
    ///
    /// A failed read.
    fn account(&self, account: &AccountId, now: LeaderTime) -> Result<AccountNow, Self::Fault>;

    /// How far its deletion is, if one is under way.
    ///
    /// # Errors
    ///
    /// A failed read, or a row that cannot be understood.
    fn erasing(&self, account: &AccountId) -> Result<Option<Erasing>, Self::Fault>;

    /// The line of the journal.
    ///
    /// # Errors
    ///
    /// A failed read.
    fn line(&self, account: &AccountId) -> Result<Option<Erased>, Self::Fault>;

    /// The first space of the account behind `after`, in the order of the numbers.
    ///
    /// # Errors
    ///
    /// A failed read.
    fn space_after(
        &self,
        account: &AccountId,
        after: Option<&SpaceId>,
    ) -> Result<Option<SpaceId>, Self::Fault>;

    /// Whether a hold lies on the space or on something in it: one of the account's admins, or one of the operator. A hold whose end was
    /// ordered stands until the order counts.
    ///
    /// # Errors
    ///
    /// A failed read. A hold that cannot be read is never "no hold".
    fn hold(&self, account: &AccountId, space: &SpaceId) -> Result<Hold, Self::Fault>;

    /// The locks on the heads and the objects of the space. It reads at most `most` rows, from `from` on.
    ///
    /// # Errors
    ///
    /// A failed read. A lock that cannot be read is never "no lock".
    fn locks(
        &self,
        account: &AccountId,
        space: &SpaceId,
        from: Option<&Mark>,
        most: u32,
    ) -> Result<LockPage, Self::Fault>;

    /// The row that keeps a space.
    ///
    /// # Errors
    ///
    /// A failed read.
    fn kept(&self, account: &AccountId, space: &SpaceId) -> Result<Option<Kept>, Self::Fault>;

    /// The earliest [`Kept::look_again`] of the account; `None` when no space is kept.
    ///
    /// # Errors
    ///
    /// A failed read.
    fn next_look(&self, account: &AccountId) -> Result<Option<LeaderTime>, Self::Fault>;

    /// Takes away at most `most` rows of a part.
    ///
    /// # Errors
    ///
    /// A failed read or write.
    fn take(&mut self, account: &AccountId, part: Part, most: u32) -> Result<Took, Self::Fault>;

    /// Writes the row that keeps a space, over the old one.
    ///
    /// # Errors
    ///
    /// A failed write.
    fn keep(&mut self, account: &AccountId, kept: &Kept) -> Result<(), Self::Fault>;

    /// Takes the row away that keeps a space. There may be none.
    ///
    /// # Errors
    ///
    /// A failed write.
    fn keep_no_more(&mut self, account: &AccountId, space: &SpaceId) -> Result<(), Self::Fault>;

    /// Writes the line of an account into the journal, over the old one. No change takes a line out.
    ///
    /// # Errors
    ///
    /// A failed write.
    fn write_line(&mut self, line: &Erased) -> Result<(), Self::Fault>;

    /// Writes how far the deletion is.
    ///
    /// # Errors
    ///
    /// A failed write.
    fn write_erasing(&mut self, erasing: &Erasing) -> Result<(), Self::Fault>;

    /// Takes that row away. The account is gone.
    ///
    /// # Errors
    ///
    /// A failed write.
    fn erasing_is_over(&mut self, account: &AccountId) -> Result<(), Self::Fault>;
}
