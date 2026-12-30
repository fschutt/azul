//! The ends of the logs of a space, as the metadata group signs them (planning/architecture.md section 5.13
//! "Append logs").
//!
//! An example. Bob is taken out of a project, and the project gets a new key. The device that makes the key
//! also says where each conversation ended, so that nobody can put a message of Bob behind that end later. A
//! device cannot read 20,000 conversations for that. It asks the metadata group for the ends, and the group
//! signs them, so an invented end has a name under it.

use azlin_regbase::{LogName, RecordPlace};
use azlin_seams::{AccountId, SpaceId, Stamp};

/// The most logs in one table: as many as a space may have.
///
/// Implements planning/architecture.md section 1.4 rule 4 (everything has a limit, stated up front).
///
/// Caller: `SignedEnds`.
pub const LOG_ENDS_MOST: usize = 20_000;

/// Where each log of a space ended at one moment.
///
/// In the signed text the fields have the numbers 1 to 4, in the order that they have here.
///
/// Implements planning/architecture.md section 5.13 (the append logs of a space).
///
/// Caller: `Signed`, `DocumentVerifier::verify_ends`; whoever makes a new key for a space.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedEnds {
    /// The account that the space belongs to.
    pub account: AccountId,
    /// The space.
    pub space: SpaceId,
    /// The leader's time when it was signed.
    pub at: Stamp,
    /// The ends in the order of the names, each log once and at most [`LOG_ENDS_MOST`]. A log without a
    /// record is not among them.
    pub ends: Vec<LogRecordEnd>,
}

/// Where one log ended.
///
/// Implements planning/architecture.md section 5.13 (the append logs of a space).
///
/// Caller: `SignedEnds`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LogRecordEnd {
    /// The log.
    pub log: LogName,
    /// Its last record, with the running hash over everything up to it.
    pub end: RecordPlace,
}
