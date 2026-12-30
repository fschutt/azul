//! Compaction of an append log: clients write the records into a pack, and the leader drops them from the
//! log (planning/architecture.md section 5.13 "server-sequenced small sealed records kept in the metadata
//! group, compacted by clients into packs", section 2.16 "`logs`: the append logs' small records before
//! compaction", section 2.5 limits "uncompacted append-log bytes per account"; build unit S16, lane
//! W1-S16a).
//!
//! The word for it is a signed record of the same log ([`TidyUp`]). The leader does not believe it. The pack
//! holds the records byte for byte, their frames are open and their contents stay sealed. So the leader runs
//! the hash over them, and compares each with the row that it still has, with its time and its signatures: the
//! running hash leaves both out, and a pack with changed signatures would take the proof away who wrote what.
//!
//! The packs of a log lie one after the other. A new one begins where the last one ends, or it takes the place of
//! the last one and goes on from there. Then its first records are compared with the ones of the old pack, because
//! the rows of those are gone. So no record is ever judged by the hash alone.
//!
//! The log changes in the step in which the record itself gets its number. The record stays in the log, so
//! whoever reads it learns in which pack the older ones lie.

use azlin_regbase::RecordNumber;
use azlin_seams::{mutant, ByteCount};

use crate::log::{record_size, AppendLog, LoggedRecord};
use crate::quota::AccountLogQuota;
use crate::record::{BeforeRecord, NotTheRecords, TidyUp};

/// What a compaction freed.
///
/// Implements planning/architecture.md section 5.13 (uncompacted bytes count against the account's
/// quota: compaction frees them).
///
/// Caller: `AppendLog::compact`; SYNC-APPLY hides the rows that were dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Freed {
    /// How many records were dropped.
    pub records: u64,
    /// The bytes they cost, released from the account's quota.
    pub bytes: ByteCount,
}

/// The last pack of a log, when a new one takes its place.
///
/// Implements planning/architecture.md section 5.13 (compacted by clients into packs).
///
/// Caller: SYNC-APPLY, for a [`TidyUp`] with `instead_of`.
#[derive(Clone, Copy, Debug)]
pub struct OldPack<'a> {
    /// What the log says about it.
    pub tidy: &'a TidyUp,
    /// Its records, from `read_pack`.
    pub records: &'a [LoggedRecord],
}

/// Why a compaction is refused. A refusal changes nothing.
///
/// Implements planning/architecture.md section 5.13 and section 2.5 (the statuses: all are
/// `bad_request` but the last two, a fault of the node).
///
/// Caller: `AppendLog::compact`; SYNC-APPLY maps it to a status.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CompactRefusal {
    /// The pack does not have the records that it is said to have.
    #[error("{0}")]
    NotTheRecords(#[from] NotTheRecords),
    /// This record stands in the pack with another number, time or signature than in the log or in the old pack.
    #[error("record {seq} is another one in the pack than in the log")]
    OtherRecord {
        /// The number of the record in the log.
        seq: RecordNumber,
    },
    /// The stretch ends with a place that is not in this log, or with one that lies in a pack since before.
    #[error("the stretch of records does not end in this log")]
    OtherEnd,
    /// The stretch does not begin where the last pack ends. Whoever reads the packs would miss records, or would
    /// find some of them twice.
    #[error("the stretch of records does not begin where the last pack ends")]
    OtherBegin,
    /// The pack that it takes the place of is not the last one of this log.
    #[error("the pack that it takes the place of is not the last one of this log")]
    OtherPack,
    /// The quota is another account's: the node wired the log to the wrong quota.
    #[error("the quota belongs to another account")]
    WrongQuota,
    /// The quota holds fewer bytes than the compaction would free: the quota and the log do not belong
    /// together.
    #[error("the quota holds fewer bytes than the records to drop")]
    QuotaUnderflow,
}

impl AppendLog {
    /// Drops the records that lie in a pack now, and releases their bytes from `q`. `in_the_pack` are all
    /// records of the pack, from `read_pack`, and `old` is the pack that it takes the place of. The same records in
    /// a new pack free nothing, and that is no error. A refusal changes nothing.
    pub fn compact(
        &mut self,
        tidy: &TidyUp,
        in_the_pack: &[LoggedRecord],
        old: Option<OldPack<'_>>,
        q: &mut AccountLogQuota,
    ) -> Result<Freed, CompactRefusal> {
        if q.account() != self.account {
            return Err(CompactRefusal::WrongQuota);
        }
        tidy.check(in_the_pack.iter().map(|row| row.record.text_bytes()))?;
        let ends_here = self.compacted == Some(tidy.through)
            || self
                .records
                .get(&tidy.through.number)
                .is_some_and(|row| row.place() == tidy.through);
        if !ends_here && !mutant!("sync_compact_end_believed") {
            return Err(CompactRefusal::OtherEnd);
        }
        let mut packed = in_the_pack.iter();
        self.goes_on(tidy, &mut packed, old)?;
        // What would go, compared and counted before anything changes. There are as many records in the pack as
        // here: its texts lead from the end of the last pack to a place of this log.
        let mut doomed: Vec<RecordNumber> = Vec::new();
        let mut bytes = ByteCount::ZERO;
        for (seq, row) in self.records.range(..=tidy.through.number) {
            if packed.next() != Some(row) && !mutant!("sync_compact_rows_uncompared") {
                return Err(CompactRefusal::OtherRecord { seq: *seq });
            }
            doomed.push(*seq);
            bytes = bytes.saturating_add(record_size(&row.record));
        }
        if !q.can_release(bytes) {
            return Err(CompactRefusal::QuotaUnderflow);
        }
        // The quota first: it cannot refuse (checked above), so the log is changed only after it.
        if !mutant!("sync_compact_quota_not_released") && q.release(bytes).is_err() {
            return Err(CompactRefusal::QuotaUnderflow);
        }
        for seq in &doomed {
            self.records.remove(seq);
        }
        self.bytes = self.bytes.saturating_sub(bytes);
        self.compacted = Some(tidy.through);
        Ok(Freed {
            // `usize` fits `u64` on every supported target (the assertion in azlin-seams).
            records: doomed.len() as u64,
            bytes,
        })
    }

    /// Whether the pack goes on where the last one ends. Leaves in `packed` what comes after that place.
    fn goes_on<'a>(
        &self,
        tidy: &TidyUp,
        packed: &mut impl Iterator<Item = &'a LoggedRecord>,
        old: Option<OldPack<'_>>,
    ) -> Result<(), CompactRefusal> {
        let old = match (tidy.instead_of, old) {
            (None, None) => {
                let here = match self.compacted {
                    None => BeforeRecord::First,
                    Some(place) => BeforeRecord::At { place },
                };
                return if tidy.from == here || mutant!("sync_compact_gap_allowed") {
                    Ok(())
                } else {
                    Err(CompactRefusal::OtherBegin)
                };
            }
            (Some(name), Some(old)) if old.tidy.pack == name => old,
            (None | Some(_), None | Some(_)) => return Err(CompactRefusal::OtherPack),
        };
        if self.compacted != Some(old.tidy.through) {
            return Err(CompactRefusal::OtherPack);
        }
        if tidy.from != old.tidy.from {
            return Err(CompactRefusal::OtherBegin);
        }
        old.tidy
            .check(old.records.iter().map(|row| row.record.text_bytes()))?;
        for row in old.records {
            if packed.next() != Some(row) && !mutant!("sync_compact_old_pack_uncompared") {
                return Err(CompactRefusal::OtherRecord { seq: row.seq });
            }
        }
        Ok(())
    }
}
