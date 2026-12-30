//! What the servers say about the account itself: its paid time ends, or it is closed.
//!
//! It comes beside each new credential ([`RefreshAnswerWire`](crate::RefreshAnswerWire)), and no e-mail
//! says the same. So the line that a program shows is how people hear of it, for example "Paid until
//! 14 January". The program has the texts, the servers send only the case and its days.
//!
//! Every day begins at midnight in UTC, and so does what it names: an account that is paid until 14 January
//! has its last paid hour on 13 January.

use azlin_cbor::{IntMap, IntMapBuilder, Value};
use azlin_regbase::DayStart;

use crate::canon::{build, day_of, uint_of};
use crate::error::{CanonicalError, WireError};

// The wire keys of a notice.
const N_CASE: u64 = 1;
const N_DAY: u64 = 2;
const N_READ_ONLY_FROM: u64 = 3;

// The numbers of the cases.
const ENDS_SOON: u64 = 1;
const ENDED: u64 = 2;
const READ_ONLY: u64 = 3;
const BANNED: u64 = 4;
const ARCHIVED: u64 = 5;

/// Where an account stands that needs its people to do something. The newest answer of the servers counts: when
/// it has no notice any more, for example after a payment, the program takes the line away.
///
/// Caller: the registry (makes it from the row of the account), the program (shows it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountNotice {
    /// It is not paid for much longer. On `ends_on` nothing changes yet either.
    EndsSoon {
        /// The first day that is not paid.
        ends_on: DayStart,
    },
    /// It is not paid any more, and works as before for some days yet.
    Ended {
        /// The first day that was not paid.
        ended_on: DayStart,
        /// From this day on people can read, copy and delete everything, and add nothing.
        read_only_from: DayStart,
    },
    /// It is not paid, and the days in which it went on as before are over. People can read, copy and delete
    /// everything, and add nothing until somebody pays. No day comes on which that ends by itself.
    ReadOnly {
        /// The first day that was not paid.
        ended_on: DayStart,
    },
    /// We have banned it. People can read and copy everything until `closes_on`, and add nothing.
    Banned {
        /// From this day on nobody can open it. Then only its owners and admins still hear this.
        closes_on: DayStart,
    },
    /// Its files lie in an offline copy, for example because nobody had paid for it for years. Nobody can open one
    /// here, and a payment alone does not change that. Only its owners and admins hear this. They can delete the
    /// account or stop its deletion, so these are the two things that the program offers.
    Archived,
}

impl AccountNotice {
    pub(crate) fn to_value(self) -> Result<Value, CanonicalError> {
        let begins = |day: DayStart| uint_of(day.start().as_secs());
        let without_a_day = |case| IntMapBuilder::new().put(N_CASE, uint_of(case));
        let map = |case, day| without_a_day(case).put(N_DAY, begins(day));
        build(match self {
            AccountNotice::EndsSoon { ends_on } => map(ENDS_SOON, ends_on),
            AccountNotice::Ended {
                ended_on,
                read_only_from,
            } => map(ENDED, ended_on).put(N_READ_ONLY_FROM, begins(read_only_from)),
            AccountNotice::ReadOnly { ended_on } => map(READ_ONLY, ended_on),
            AccountNotice::Banned { closes_on } => map(BANNED, closes_on),
            AccountNotice::Archived => without_a_day(ARCHIVED),
        })
    }

    /// `None` for a case that only newer servers know. This program has no text for it, and that is no reason
    /// to go without the credential that comes with it.
    pub(crate) fn from_value(value: &Value) -> Result<Option<AccountNotice>, WireError> {
        let mut map = IntMap::new(value)?;
        let case = map.req_u64(N_CASE)?;
        let mut day = |key| day_of(map.req_u64(key)?, key);
        let notice = match case {
            ENDS_SOON => AccountNotice::EndsSoon {
                ends_on: day(N_DAY)?,
            },
            ENDED => AccountNotice::Ended {
                ended_on: day(N_DAY)?,
                read_only_from: day(N_READ_ONLY_FROM)?,
            },
            READ_ONLY => AccountNotice::ReadOnly {
                ended_on: day(N_DAY)?,
            },
            BANNED => AccountNotice::Banned {
                closes_on: day(N_DAY)?,
            },
            ARCHIVED => AccountNotice::Archived,
            _ => return Ok(None),
        };
        map.finish()?;
        Ok(Some(notice))
    }
}
