//! How far the author of a signed thing had read the two lists that say who may write (planning/architecture.md
//! section 5.9). The entry of the files (libs/space-log) and the record of a log (libs/sync-node) both say it,
//! in the same words.

use core::fmt;

use azlin_cbor::Value;
use azlin_regbase::written::{case, case_of, fields, group, parts};
use azlin_regbase::{Beside, NotRead, Place, Written};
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

impl Position {
    /// Whether its author had read at least as far as the one of `other`, in both lists. Along the log of a
    /// space this never goes back.
    ///
    /// Two places with one number and two hashes say that one of the two authors has invented his. Which one it
    /// is says the list, and not the order of the entries. So that alone is no step back: otherwise somebody who
    /// signs an invented hash would keep everybody after him from writing.
    ///
    /// Implements planning/architecture.md section 5.13 (what a device refuses).
    ///
    /// Caller: the walk along a log in libs/space-log.
    #[must_use]
    pub fn reaches(&self, other: &Position) -> bool {
        !is_earlier(&self.space_chain, &other.space_chain)
            && !is_earlier(&self.team_log, &other.team_log)
    }

    /// The later place in each of the two lists. Of two with one number it is the one of `other`.
    ///
    /// Implements planning/architecture.md section 5.13 (a right is looked up at the new key once more).
    ///
    /// Caller: the check of an entry in libs/space-log, with the place of a new key as `other`.
    #[must_use]
    pub fn later_of(&self, other: &Position) -> Position {
        let later = |own: Place, other: Place| match own.beside(&other) {
            Beside::After | Beside::LaterRestore => own,
            Beside::Same | Beside::OtherHash | Beside::Before | Beside::EarlierRestore => other,
        };
        Position {
            space_chain: later(self.space_chain, other.space_chain),
            team_log: later(self.team_log, other.team_log),
        }
    }
}

/// Whether somebody who names `place` had read less of a list than somebody who names `other`: he had stopped at
/// an earlier entry, or had not heard of a restore that the other one knew.
///
/// Implements planning/architecture.md section 5.13 (what a device refuses).
///
/// Caller: `Position::reaches`; the places of guests in libs/space-log.
#[must_use]
pub fn is_earlier(place: &Place, other: &Place) -> bool {
    match place.beside(other) {
        Beside::Before | Beside::EarlierRestore => true,
        Beside::Same | Beside::OtherHash | Beside::After | Beside::LaterRestore => false,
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
