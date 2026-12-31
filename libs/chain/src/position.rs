//! How far the author of a signed thing had read the two lists that say who may write (planning/architecture.md
//! section 5.9). The entry of the files (libs/space-log) and the record of a log (libs/sync-node) both say it,
//! in the same words.

use core::fmt;

use azlin_cbor::Value;
use azlin_regbase::written::{case, case_of, fields, group, parts};
use azlin_regbase::{NotRead, Place, Written};
use azlin_seams::AccountId;

/// How far an author had read the member list of the space and the log of the team.
///
/// Implements planning/architecture.md section 5.9 (the team log and the space chains).
///
/// Caller: the body of an entry in libs/space-log, the author of a record in libs/sync-node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Position {
    /// The place in the member list of the space.
    pub space_chain: Place,
    /// The place in the team log of the account that the space belongs to. A guest who cannot read that log
    /// takes it from the entry before his own.
    pub team_log: Place,
}

/// The comparisons go by the numbers alone. That is right for places that this device has found in its own lists, with the
/// answer [`azlin_regbase::Fits::Same`], and for no others: ask that first, for both positions.
///
/// Example: Bob was taken out with entry 57 of the team log, and later a restore set the log back to entry 80. Bob names
/// entry 40 "after the restore". Somebody who compares the numbers of the restores first takes his place for a later one
/// than entry 60 from before it. Both are in the log of today, and there 40 comes before 60.
impl Position {
    /// Whether its author had read at least as far as the one of `other`, in both lists. Along the log of a
    /// space this never goes back.
    ///
    /// Implements planning/architecture.md section 5.13 (what a device refuses).
    ///
    /// Caller: the walk along a log in libs/space-log.
    #[must_use]
    pub fn reaches(&self, other: &Position) -> bool {
        self.space_chain.seq >= other.space_chain.seq && self.team_log.seq >= other.team_log.seq
    }

    /// The later place in each of the two lists. Of two with one number it is the one of `other`.
    ///
    /// Implements planning/architecture.md section 5.13 (a right is looked up at the new key once more).
    ///
    /// Caller: the check of an entry in libs/space-log, with the place of a new key as `other`.
    #[must_use]
    pub fn later_of(&self, other: &Position) -> Position {
        let later = |own: Place, other: Place| if own.seq > other.seq { own } else { other };
        Position {
            space_chain: later(self.space_chain, other.space_chain),
            team_log: later(self.team_log, other.team_log),
        }
    }
}

/// Only the numbers. A person has nothing from the hashes.
impl fmt::Display for Position {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} of the member list and {} of the team log",
            self.space_chain.seq, self.team_log.seq
        )
    }
}

impl Written for Position {
    fn to_value(&self) -> Value {
        group([self.space_chain.to_value(), self.team_log.to_value()])
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        let [space_chain, team_log] = fields(value)?;
        Ok(Position {
            space_chain: Written::from_value(space_chain)?,
            team_log: Written::from_value(team_log)?,
        })
    }
}

/// The account of an author. The ids of two accounts are independent, so a guest with the member id of
/// somebody in the team is somebody else.
///
/// Implements planning/architecture.md section 5.9 (the team log and the space chains).
///
/// Caller: the author of an entry in libs/space-log, the author of a record in libs/sync-node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Home {
    /// The account that the space belongs to.
    Here,
    /// Another account: the author is a guest.
    Elsewhere {
        /// The guest's account.
        account: AccountId,
        /// The place in the team log of that account at which the guest's device is looked up.
        log: Place,
    },
}

impl Written for Home {
    fn to_value(&self) -> Value {
        match self {
            Home::Here => case(1, []),
            Home::Elsewhere { account, log } => case(2, [account.to_value(), log.to_value()]),
        }
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        match case_of(value)? {
            (1, rest) => {
                let [] = parts(rest)?;
                Ok(Home::Here)
            }
            (2, rest) => {
                let [account, log] = parts(rest)?;
                Ok(Home::Elsewhere {
                    account: Written::from_value(account)?,
                    log: Written::from_value(log)?,
                })
            }
            _ => Err(NotRead::UnknownCase),
        }
    }
}
