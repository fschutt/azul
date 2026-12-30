//! The places and the numbers of a log (planning/architecture.md section 5.13 "Append logs (`log_append`,
//! `log_get`): server-sequenced small sealed records kept in the metadata group, compacted by clients into packs").
//!
//! The registry keeps the records in its tables and gives each one its number. The devices check the numbers. Both take
//! the rule for them from here.
//!
//! ```text
//! 1, 2, ... 90, 91, ... 100          the server burns down. The copy of the evening before ends with 90
//! 1, 2, ... 90, 4294967386, ...      4294967386 is 90 plus 2^32
//! ```
//!
//! After a restore the server does not know that there were ten more records. If it called the next one 91, a phone that
//! has read the lost 91 could not say which of the two somebody means. Nothing that was written in between can have
//! reached a number so far above. So a device knows two ways in which the numbers go on, and every other gap is
//! a record that somebody leaves out.

use azlin_regbase::{RecordNumber, RecordPlace};
use azlin_seams::{mutant, ByteCount, Hash48, SpaceId, Stamp};

use crate::record::{SignedRecord, WhichLog};

/// What a stored record costs besides its bytes: the number, the stamp and the running hash of a row.
///
/// Implements planning/architecture.md section 2.16 (`logs`) and section 5.13 (uncompacted bytes count).
///
/// Caller: the registry, for the bytes that a row counts against [`LOG_CAP`].
pub const RECORD_OVERHEAD: ByteCount = ByteCount::new(64);

/// The most bytes of messages that all logs of one account have in the registry, before a device puts them into a pack: 1 GiB
/// (the limits table of planning/architecture.md section 2.5; an estimate). One limit for the account and not one for
/// each log: a bot that writes into a hundred logs fills one gibibyte and not a hundred. An order, and the word that old
/// records lie in a pack, are taken in any case. Otherwise a full account could neither delete nor make room.
///
/// Implements planning/architecture.md section 2.5 (limits) and section 5.13 (append logs).
///
/// Caller: the registry.
pub const LOG_CAP: ByteCount = ByteCount::gib(1);

/// How far the numbers of a log go on above the last one in a copy, for each time that the whole storage was set back.
///
/// Implements planning/architecture.md section 5.13 (server-sequenced records) and section 2.17 (after a restore).
///
/// Caller: `number_after`, `ReadLog`.
pub const ABOVE_A_COPY: u64 = 1 << 32;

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
/// record. `restores` says how often the whole storage was set back since that one was written, or in all when there is
/// none: a new log can have been there before, with records that the copy does not know.
///
/// `restore_as_of` sets back the files of one space. Its logs go on with the next number, so it does not count here.
///
/// `None`: the log has used every number.
///
/// Implements planning/architecture.md section 5.13 (server-sequenced records) and section 2.17 (after a restore).
///
/// Caller: the registry, when it gives a record its place; `ReadLog`.
pub fn number_after(last: Option<RecordNumber>, restores: u32) -> Option<RecordNumber> {
    let last = get(last);
    let more = match restores {
        0 => 1,
        _ if mutant!("sync_number_goes_on_after_a_restore") => 1,
        times => u64::from(times).checked_mul(ABOVE_A_COPY)?,
    };
    RecordNumber::new(last.checked_add(more)?)
}

/// How often the whole storage was set back between two records with these numbers, 0 when one follows the other. `None`:
/// there is a record between the two, or `number` does not lie behind `last`.
pub(crate) fn restores_between(last: Option<RecordNumber>, number: RecordNumber) -> Option<u32> {
    let Ok(restores) = u32::try_from(number.get().checked_sub(get(last))? / ABOVE_A_COPY) else {
        return None;
    };
    (number_after(last, restores) == Some(number)).then_some(restores)
}

/// The number, and 0 for a log without a record.
fn get(last: Option<RecordNumber>) -> u64 {
    match last {
        Some(last) => last.get(),
        None => 0,
    }
}
