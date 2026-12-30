//! The places and the numbers of a log (planning/architecture.md section 5.13 "Append logs (`log_append`,
//! `log_get`): server-sequenced small sealed records kept in the metadata group, compacted by clients into packs").
//!
//! The registry keeps the records in its tables and gives each one its number. The devices check the numbers. Both take
//! the rule for them from here.
//!
//! ```text
//! 1, 2, ... 90, 91, ... 100      Friday: the server burns down. The copy of the evening before ends with 90
//! 1, 2, ... 90, F·2^32 + 91      the first message after the restore F
//! 1, 2, ... 90, S·2^32 + 91      Saturday: the same copy is brought back once more, by the restore S
//! ```
//!
//! After a restore the server does not know that there were ten more records. If it called the next one 91, a phone that
//! has read the lost 91 could not say which of the two somebody means. So the number of a record says after which
//! restore it was written ([`RecordNumber::restore`]), and the places count on without a gap ([`RecordNumber::place`]).
//! Every gap in the places is a record that somebody leaves out.

use azlin_regbase::{RecordNumber, RecordPlace};
use azlin_seams::{mutant, ByteCount, Hash48, RestoreEpoch, SpaceId, Stamp};

use crate::record::{SignedRecord, WhichLog};

/// What a stored record costs besides its bytes: the number, the stamp and the running hash of a row.
///
/// Implements planning/architecture.md section 2.16 (`logs`) and section 5.13 (uncompacted bytes count).
///
/// Caller: the registry, for the bytes that a row counts against [`LOG_CAP`].
pub const RECORD_OVERHEAD: ByteCount = ByteCount::new(64);

/// The most bytes of messages that all logs of one account have in the registry, before a device puts them into a pack: 2 GiB
/// (the limits table of planning/architecture.md section 2.5; an estimate). One limit for the account and not one for
/// each log: a bot that writes into a hundred logs fills two gibibytes and not two hundred. An order, and the word that old
/// records lie in a pack, are taken in any case. Otherwise a full account could neither delete nor make room.
///
/// Implements planning/architecture.md section 2.5 (limits) and section 5.13 (append logs).
///
/// Caller: the registry.
pub const LOG_CAP: ByteCount = ByteCount::gib(2);

/// Which log: a space, and which one of its logs.
///
/// Implements planning/architecture.md section 5.13 (append logs) and section 5.12 (a link's comment
/// log), section 5.14 (the `system_audit` space).
///
/// Caller: `ReadLog`; the `log_append` and `log_get` verbs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LogId {
    /// The space the log belongs to.
    pub space: SpaceId,
    /// Which log of the space.
    pub log: WhichLog,
}

impl LogId {
    /// The log that a record names.
    pub fn of(record: &SignedRecord) -> LogId {
        let text = record.text();
        LogId {
            space: text.space,
            log: text.log,
        }
    }
}

/// A record with the place that the server gave it and the leader's stamp.
///
/// Implements planning/architecture.md section 5.13 (server-sequenced records) and section 2.16
/// (`logs`).
///
/// Caller: `write_pack`, `TidyUp::open`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoggedRecord {
    /// The number.
    pub seq: RecordNumber,
    /// The leader's stamp of the append.
    pub at: Stamp,
    /// The running hash over everything up to this record.
    pub running: Hash48,
    /// The record.
    pub record: SignedRecord,
}

impl LoggedRecord {
    /// The place, as a later record names it.
    pub fn place(&self) -> RecordPlace {
        RecordPlace {
            number: self.seq,
            running: self.running,
        }
    }
}

/// The number of the next record of a log. `last` is the number of the last one that is there, `None` for a log without a
/// record. `restore` is the newest restore of the **whole storage** at this moment, 0 without one. It is this one for a space
/// that is younger than the restore too. Otherwise the first records of such a space would say 0, and after the next
/// restore, whose row names this one, no device could tell that they are still there.
///
/// `restore_as_of` sets back the files of one space. Its logs go on, so it does not count here.
///
/// `None`: `restore` is an earlier one than the last record names, or has a number of 2^32 or more, or the log has used
/// every place.
///
/// Implements planning/architecture.md section 5.13 (server-sequenced records) and section 2.17 (after a restore).
///
/// Caller: the registry, when it gives a record its place; `write_pack`, `TidyUp::open`.
pub fn number_after(last: Option<RecordNumber>, restore: RestoreEpoch) -> Option<RecordNumber> {
    let (place, before) = match last {
        Some(last) => (last.place(), last.restore()),
        None => (0, RestoreEpoch::ZERO),
    };
    if restore < before {
        return None;
    }
    let restore = if mutant!("sync_number_goes_on_after_a_restore") {
        before
    } else {
        restore
    };
    RecordNumber::at(restore, place.checked_add(1)?)
}
