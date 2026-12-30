//! The bytes of a pack with old records of a log (planning/architecture.md section 5.13 "Append logs":
//! "compacted by clients into packs").
//!
//! An example. The conversation "Contract with Müller" has 5,000 messages. Anna's laptop writes the first 4,000
//! into a pack and says so with a [`TidyUp`](crate::TidyUp). The node opens the pack, compares it with its own rows,
//! and only then hides them. A new laptop opens the pack later and computes the same running hash as somebody
//! who read the messages one by one.
//!
//! | part | bytes |
//! |---|---|
//! | the mark | 16 |
//! | for each record: its length | 4, the largest digit first |
//! | the record | deterministic CBOR, `{1: number, 2: time, 3: {1: text, 2: signatures, 3: proofs}}` |
//!
//! The frame of a record is open, and what somebody wrote in it stays sealed. The running hashes do not stand
//! there: whoever reads the pack computes them.

use azlin_cbor::{decode, encode, Limits, Value};
use azlin_regbase::written::{fields, group};
use azlin_regbase::{NotRead, RecordNumber, Written};
use azlin_seams::{mutant, ByteCount, Hash48, Stamp};

use crate::log::LoggedRecord;
use crate::record::{BeforeRecord, SignedRecord};

/// The most bytes of a pack with records. A node holds the whole pack in memory while it compares it.
///
/// Implements planning/architecture.md section 1.4 rule 4 and section 5.13 (compacted by clients into packs).
///
/// Caller: `write_pack`, `read_pack`; the node, before it reads the object.
pub const RECORD_PACK_MAX: ByteCount = ByteCount::mib(4);

const MARK: &[u8; 16] = b"azlin-records-1\n";

/// One record: the longest text, its signatures, and the frame.
const ROW_LIMITS: Limits = Limits {
    max_input: 96 * 1024,
    max_depth: 6,
    max_items: 64,
    max_total_items: 64,
    max_text: 72 * 1024,
};

/// Why some bytes are no pack with records, or why these records cannot be written into one.
///
/// Implements planning/architecture.md section 5.13 (compacted by clients into packs).
///
/// Caller: `write_pack`, `read_pack`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoRecordPack {
    /// It begins with something else.
    #[error("it does not begin as a pack with records")]
    Mark,
    /// It is longer than [`RECORD_PACK_MAX`].
    #[error("it is too long")]
    TooLong,
    /// There is no record in it.
    #[error("it has no record")]
    Empty,
    /// This one of its records is cut off, or is not written in the one form that a record has.
    #[error("the record at position {index} cannot be read")]
    Unreadable {
        /// Which one, counted from 0.
        index: usize,
    },
    /// The number does not come after the one before it.
    #[error("record {seq} does not come after the one before it")]
    NotInOrder {
        /// The number.
        seq: RecordNumber,
    },
}

/// The bytes of a pack with these records, which begin after `begin`.
///
/// Implements planning/architecture.md section 5.13 (compacted by clients into packs).
///
/// Caller: the device that tidies up a log.
pub fn write_pack(begin: BeforeRecord, rows: &[LoggedRecord]) -> Result<Vec<u8>, NoRecordPack> {
    let mut last = number_of(begin);
    let mut pack = MARK.to_vec();
    for (index, row) in rows.iter().enumerate() {
        last = after(last, row.seq)?;
        let bytes =
            encode(&value_of(row), &ROW_LIMITS).map_err(|_| NoRecordPack::Unreadable { index })?;
        let length = u32::try_from(bytes.len()).map_err(|_| NoRecordPack::TooLong)?;
        pack.extend_from_slice(&length.to_be_bytes());
        pack.extend_from_slice(&bytes);
        if ByteCount::of_len(pack.len()) > RECORD_PACK_MAX {
            return Err(NoRecordPack::TooLong);
        }
    }
    if rows.is_empty() {
        return Err(NoRecordPack::Empty);
    }
    Ok(pack)
}

/// The records of a pack that begins after `begin`, with the running hash at each of them. Whether they are the
/// ones of the log is the question of [`TidyUp::check`](crate::TidyUp::check), and who wrote them the one of
/// [`SignedRecord::check`].
///
/// Implements planning/architecture.md section 5.13 (compacted by clients into packs).
///
/// Caller: the node, for `AppendLog::compact`; the device that opens an old conversation.
pub fn read_pack(begin: BeforeRecord, pack: &[u8]) -> Result<Vec<LoggedRecord>, NoRecordPack> {
    if ByteCount::of_len(pack.len()) > RECORD_PACK_MAX {
        return Err(NoRecordPack::TooLong);
    }
    let mut rest = pack.strip_prefix(MARK).ok_or(NoRecordPack::Mark)?;
    let mut last = number_of(begin);
    let mut running = match begin {
        BeforeRecord::First => Hash48::ZERO,
        BeforeRecord::At { place } => place.running,
    };
    let mut rows = Vec::new();
    while !rest.is_empty() {
        let unreadable = NoRecordPack::Unreadable { index: rows.len() };
        let (bytes, behind) = first_of(rest).ok_or(unreadable)?;
        let value = decode(bytes, &ROW_LIMITS).map_err(|_| unreadable)?;
        let (seq, at, record) = parts_of(&value).map_err(|_| unreadable)?;
        last = after(last, seq)?;
        running = record.running(&running);
        rows.push(LoggedRecord {
            seq,
            at,
            running,
            record,
        });
        rest = behind;
    }
    if rows.is_empty() {
        return Err(NoRecordPack::Empty);
    }
    Ok(rows)
}

fn number_of(begin: BeforeRecord) -> Option<RecordNumber> {
    match begin {
        BeforeRecord::First => None,
        BeforeRecord::At { place } => Some(place.number),
    }
}

/// The numbers rise. After a restore they can have a gap.
fn after(
    last: Option<RecordNumber>,
    seq: RecordNumber,
) -> Result<Option<RecordNumber>, NoRecordPack> {
    if last.is_some_and(|last| seq <= last) && !mutant!("sync_pack_any_order") {
        Err(NoRecordPack::NotInOrder { seq })
    } else {
        Ok(Some(seq))
    }
}

/// The bytes of the first record, and what follows them.
fn first_of(rest: &[u8]) -> Option<(&[u8], &[u8])> {
    let (length, rest) = rest.split_first_chunk::<4>()?;
    // A `u32` fits a `usize` on every supported target.
    rest.split_at_checked(u32::from_be_bytes(*length) as usize)
}

fn value_of(row: &LoggedRecord) -> Value {
    group([
        row.seq.to_value(),
        row.at.to_value(),
        group([
            Value::Bytes(row.record.text_bytes().to_vec()),
            Value::Bytes(row.record.signatures().to_vec()),
            Value::Array(
                row.record
                    .passkeys()
                    .iter()
                    .map(Written::to_value)
                    .collect(),
            ),
        ]),
    ])
}

fn parts_of(value: &Value) -> Result<(RecordNumber, Stamp, SignedRecord), NotRead> {
    let [seq, at, record] = fields(value)?;
    let [text, signatures, proofs] = fields(record)?;
    let text = text.as_bytes().ok_or(NotRead::OtherKind)?;
    let signatures = signatures.as_bytes().ok_or(NotRead::OtherKind)?.to_vec();
    let proofs = proofs.as_array().ok_or(NotRead::OtherKind)?;
    let proofs = proofs
        .iter()
        .map(Written::from_value)
        .collect::<Result<Vec<_>, _>>()?;
    let record = SignedRecord::read(text, signatures, proofs).map_err(|_| NotRead::NotAllowed)?;
    Ok((Written::from_value(seq)?, Written::from_value(at)?, record))
}
