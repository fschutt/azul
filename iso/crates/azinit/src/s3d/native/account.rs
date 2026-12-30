//! What an account may do now. That is not a question of who asks (`credential.rs`), but of the account
//! itself: whether it is paid, whether its operator holds it, whether somebody used its recovery code.
//!
//! The rows of the control database say it, and one table says what each state allows
//! ([`DriveAccess::permits`]). The old door goes by the same table.

use azlin_proto::control::{Bucket as Row, BucketOp, DriveAccess, ReadOnlyWhy};
use azlin_proto::units::{ByteSize, DbClock, UnixSecs};
use azlin_regbase::LeaderTime;
use azlin_wire::verbs::ObjectClass;

use super::answer::Refused;
use super::room::Room;

/// Which server has the account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Home {
    Here,
    /// It moved to other servers, and here is the copy that it left. That is read until the move is over.
    Elsewhere,
}

/// Whether the account moves to other servers now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    No,
    /// What is written now could stay behind, so nothing is.
    Runs,
}

/// What stands beside the row of an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Around {
    pub home: Home,
    pub moves: Move,
    /// What the account held when it became read-only, once the leader has written that down.
    pub frozen_at: Option<ByteSize>,
}

/// An account, as the control database has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    /// Each state that it is in. Something is allowed when all of them allow it.
    states: Vec<DriveAccess>,
    home: Home,
    /// Nobody deletes anything before this time.
    deletes_from: Option<LeaderTime>,
    quota: ByteSize,
    frozen_at: Option<ByteSize>,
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
    /// The account of a row, at the time `now`. The row of a deleted account stands there for a while, and such an
    /// account is closed: its devices hear that, and not that they are strangers.
    #[must_use]
    pub fn of(row: &Row, around: Around, now: LeaderTime) -> Account {
        let mut states = Vec::new();
        if row.deleted_at.is_some() {
            states.push(DriveAccess::Closed);
        }
        if let Some(until) = row.ban_until {
            states.push(if after(now, UnixSecs::new(until)) {
                DriveAccess::Closed
            } else {
                DriveAccess::Banned
            });
        }
        if row.read_only {
            states.push(DriveAccess::ReadOnly(row.read_only_reason));
        }
        match around.moves {
            Move::Runs => states.push(DriveAccess::ReadOnly(ReadOnlyWhy::Moving)),
            Move::No => {}
        }
        Account {
            states,
            home: around.home,
            deletes_from: row
                .lockdown_until
                .filter(|until| !after(now, UnixSecs::new(*until)))
                .and_then(|until| u64::try_from(until).ok())
                .map(LeaderTime::from_secs),
            quota: row.quota_bytes,
            frozen_at: around.frozen_at,
        }
    }

    fn may(&self, op: BucketOp) -> Result<(), Refused> {
        match (self.home, op) {
            (Home::Elsewhere, BucketOp::Read) | (Home::Here, _) => {}
            // a write here would stay in the copy that is thrown away
            (Home::Elsewhere, _) => return Err(Refused::Busy),
        }
        match self.states.iter().find(|state| !state.permits(op)) {
            None => Ok(()),
            Some(state) => Err(why(*state)),
        }
    }

    /// # Errors
    /// The account is closed or locked.
    pub fn may_read(&self) -> Result<(), Refused> {
        self.may(BucketOp::Read)
    }

    /// # Errors
    /// Its state does not take deletes.
    pub fn may_delete(&self) -> Result<(), Refused> {
        self.may(BucketOp::Delete)
    }

    /// Until when nobody deletes: somebody used the recovery code, and a thief who has it cannot delete
    /// anything in this time.
    #[must_use]
    pub const fn deletes_from(&self) -> Option<LeaderTime> {
        self.deletes_from
    }

    /// How much the account may hold after this write. The leader of the metadata group asks that again with its
    /// own rows; here it refuses an upload before its body was sent.
    ///
    /// # Errors
    /// The account takes no such write.
    pub fn room(&self, writes: Writes) -> Result<Room, Refused> {
        self.may(writes.op())?;
        let plan = self.quota;
        match (writes, self.may(BucketOp::Write), self.frozen_at) {
            (Writes::Files, _, _) => Ok(Room::Plan { plan }),
            // it is not paid, or it has more than it pays for since its plan became smaller
            (Writes::Index, _, Some(held)) => Ok(Room::HeldAndMore { held, plan }),
            (Writes::Index, Ok(()), None) => Ok(Room::PlanAndMore { plan }),
            // what it held is not written down yet
            (Writes::Index, Err(why), None) => Err(why),
        }
    }
}

/// Whether the second `until` is over at `now`. It belongs to the time after.
fn after(now: LeaderTime, until: UnixSecs<DbClock>) -> bool {
    u64::try_from(until.get()).map_or(true, |until| now.as_secs() >= until)
}

/// What a client hears of the state that stood in his way.
fn why(state: DriveAccess) -> Refused {
    match state {
        DriveAccess::ReadOnly(ReadOnlyWhy::Unpaid) => Refused::Unpaid,
        // that ends by itself
        DriveAccess::ReadOnly(ReadOnlyWhy::Moving) => Refused::NotNow,
        DriveAccess::ReadOnly(ReadOnlyWhy::Archived) | DriveAccess::Closed => Refused::Shut,
        DriveAccess::ReadOnly(
            ReadOnlyWhy::LockdownPending
            | ReadOnlyWhy::Operator
            | ReadOnlyWhy::Closing
            | ReadOnlyWhy::Unknown,
        )
        | DriveAccess::Banned
        // it allows everything, so it stands in nobody's way
        | DriveAccess::Writable => Refused::ReadOnly,
    }
}

#[cfg(test)]
#[path = "account_test.rs"]
mod tests;
