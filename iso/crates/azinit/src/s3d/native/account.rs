//! What an account may do now. That is not a question of who asks (`credential.rs`), but of the account
//! itself: whether it is paid, whether its operator holds it, whether it is being deleted.
//!
//! Its row in the registry says it, and one table says what each state allows ([`DriveAccess::permits`]). The registry goes
//! by the same row and the same table when it applies an order, for example a delete.

use azlin_proto::control::{BucketOp, DriveAccess, ReadOnlyWhy};
use azlin_proto::units::ByteSize;
use azlin_regbase::LeaderTime;
use azlin_registry::account::{files, Files};
use azlin_registry::check::{access, AccountSays};
use azlin_registry::rows::AccountRow;
use azlin_seams::ByteCount;
use azlin_wire::verbs::ObjectClass;

use super::answer::Refused;
use super::room::{Room, Used};

/// An account, as the registry has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    access: DriveAccess,
    plan: ByteSize,
    files: Files,
    used: Used,
    whose: Whose,
}

/// Whose account something is about, for whoever asks. A guest reads in a space of somebody else's account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Whose {
    /// His own.
    Own,
    SomebodyElses,
}

impl Whose {
    /// What he hears. "Your account is closed" is for the people of the account only.
    #[must_use]
    pub fn hears(self, why: Refused) -> Refused {
        match (self, why) {
            (Whose::SomebodyElses, Refused::Shut) => Refused::ShutElsewhere,
            (Whose::Own | Whose::SomebodyElses, why) => why,
        }
    }
}

/// What a device writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Writes {
    /// The pieces of files.
    Files,
    /// The head, an entry of the log, a checkpoint. To delete a file on an encrypted drive is to write
    /// these, so an account that is full or unpaid may still do it ([`Room`]).
    Index,
}

impl Writes {
    /// What an object of this class is.
    #[must_use]
    pub const fn of(class: ObjectClass) -> Writes {
        match class {
            ObjectClass::Pack | ObjectClass::Drop => Writes::Files,
            // the records of a conversation go out of the metadata when they lie in a pack, so a full account may
            // tidy up too. The room beyond its plan is small, whoever uses it
            ObjectClass::Repository | ObjectClass::Records => Writes::Index,
        }
    }

    const fn op(self) -> BucketOp {
        match self {
            Writes::Files => BucketOp::Write,
            Writes::Index => BucketOp::IndexCommit,
        }
    }
}

impl Account {
    /// The account of a row at the time `now`, while its objects have `stored` and `used` counts against its plan. What counts
    /// is more than the objects: the uploads that are not finished yet stand in it too.
    #[must_use]
    pub fn of(row: &AccountRow, stored: ByteCount, used: Used, now: LeaderTime) -> Account {
        Account {
            access: access(row, now),
            plan: ByteSize::new(row.quota.get()),
            files: files(row, stored),
            used,
            whose: Whose::Own,
        }
    }

    /// The same account, for somebody who asks for what is in it.
    #[must_use]
    pub const fn seen_by(self, whose: Whose) -> Account {
        Account { whose, ..self }
    }

    fn may(&self, op: BucketOp) -> Result<(), Refused> {
        if self.access.permits(op) {
            Ok(())
        } else {
            Err(self.whose.hears(says(self.access).into()))
        }
    }

    /// # Errors
    /// The account is closed or locked.
    pub fn may_read(&self) -> Result<(), Refused> {
        self.may(BucketOp::Read)
    }

    /// Whether it takes deletes. The registry asks the same again in the step in which it deletes.
    ///
    /// # Errors
    /// Its state does not take them.
    pub fn may_delete(&self) -> Result<(), Refused> {
        self.may(BucketOp::Delete)
    }

    /// The bytes that count against its plan.
    #[must_use]
    pub const fn used(&self) -> Used {
        self.used
    }

    /// How much the account may hold after this write. The leader of the metadata group asks that again with its
    /// own rows; here it refuses an upload before its body was sent.
    ///
    /// # Errors
    /// The account takes no such write.
    pub fn room(&self, writes: Writes) -> Result<Room, Refused> {
        self.may(writes.op())?;
        let plan = self.plan;
        Ok(match (writes, self.files) {
            (Writes::Files, Files::Fit(_) | Files::Stopped { .. }) => Room::Plan { plan },
            (Writes::Index, Files::Fit(_)) => Room::PlanAndMore { plan },
            // it is not paid, or it has more than it pays for since its plan became smaller
            (Writes::Index, Files::Stopped { held }) => Room::HeldAndMore {
                held: ByteSize::new(held.get()),
                plan,
            },
        })
    }
}

/// What the registry says about an account in this state.
const fn says(state: DriveAccess) -> AccountSays {
    match state {
        DriveAccess::ReadOnly(why) => AccountSays::ReadOnly(why),
        DriveAccess::Banned => AccountSays::Banned,
        // one that writes takes everything, so it never comes here
        DriveAccess::Closed | DriveAccess::Writable => AccountSays::Closed,
    }
}

/// What a client hears of the state that stood in his way, also when the registry has said it.
impl From<AccountSays> for Refused {
    fn from(says: AccountSays) -> Refused {
        match says {
            AccountSays::ReadOnly(ReadOnlyWhy::Unpaid) => Refused::Unpaid,
            // that ends by itself
            AccountSays::ReadOnly(ReadOnlyWhy::Moving) => Refused::NotNow,
            AccountSays::ReadOnly(ReadOnlyWhy::Archived) | AccountSays::Closed => Refused::Shut,
            AccountSays::ReadOnly(
                ReadOnlyWhy::LockdownPending
                | ReadOnlyWhy::Operator
                | ReadOnlyWhy::Closing
                | ReadOnlyWhy::Unknown,
            )
            | AccountSays::Banned => Refused::ReadOnly,
        }
    }
}

#[cfg(test)]
#[path = "account_test.rs"]
mod tests;
