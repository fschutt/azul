//! The server-sequenced append logs: `log_append` and `log_get` (planning/architecture.md section
//! 5.13 "Append logs (`log_append`, `log_get`): server-sequenced small sealed records kept in the
//! metadata group, compacted by clients into packs. They serve chat, audit segments and mail state
//! markers. One CAS head per busy channel would make every append race ... Every record carries
//! `author_device` and a signature", section 2.5 limits "`log_append` record | 64 KiB | `bad_request`",
//! section 2.16 "`logs`: the append logs' small records before compaction"; build unit S16, lane
//! W1-S16a).
//!
//! THE STATE MACHINE. An [`AppendLog`] is one log: records in the order the leader applies them, with the
//! number, the stamp and the running hash that the leader gives them, and a prefix that clients have
//! compacted into packs. It is deterministic (every voter applies the same entry to the same state), reads no
//! clock and does no I/O. Persistence is the `logs` table's (SYNC-APPLY); [`AppendLog::resume`] rebuilds a
//! log from its rows and refuses rows that do not hold together.
//!
//! THE CHECKS OF AN APPEND, in order, each with its own refusal (a refused append changes nothing, not
//! the log and not the quota): the quota is the account's own; the record names this log; its author may
//! write here and has signed it; the place that it names is there; there is one more number; the account's
//! uncompacted bytes stay within the cap. A record that stands there already gets its old place as the answer,
//! so a message whose answer got lost does not stand there twice.
//!
//! WHAT THE AUTHOR SIGNS is the text of a [`SignedRecord`]: the space, the log, who he is, and the last place
//! that he had read. So a record cannot be moved into another log, another space or under another author. The
//! number, the stamp and the running hash are the server's and are not signed. The next record names them, and
//! that one is signed.

use core::fmt;
use std::collections::BTreeMap;

use azlin_regbase::{RecordNumber, RecordPlace};
use azlin_seams::{mutant, AccountId, ByteCount, Hash48, Hash48Writer, SpaceId, Stamp};

use crate::access::{RecordRefused, SpaceAccess};
use crate::quota::{AccountLogQuota, CompactNotice};
use crate::record::{BeforeRecord, SignedRecord, WhichLog};

/// What a stored record costs besides its text and what stands beside it: the number, the stamp and the
/// running hash of a row. A record is charged to the quota at this plus its parts.
///
/// Implements planning/architecture.md section 2.16 (`logs`) and section 5.13 (uncompacted bytes count).
///
/// Caller: `record_size`.
pub const RECORD_OVERHEAD: ByteCount = ByteCount::new(64);

/// The most records of one `log_get` page.
///
/// Implements planning/architecture.md section 1.4 rule 4 and section 5.13 (`log_get`); an estimate
/// (DRIFT X-DELTA-W1S16A-5).
///
/// Caller: `AppendLog::read`.
pub const READ_PAGE_MAX: u16 = 256;

/// The most bytes of one `log_get` page (the records' sizes, `record_size`), whatever the reader
/// asked for.
///
/// Implements planning/architecture.md section 1.4 rule 4 and section 5.13 (`log_get`); an estimate
/// (DRIFT X-DELTA-W1S16A-5).
///
/// Caller: `AppendLog::read`.
pub const READ_PAGE_BYTES: ByteCount = ByteCount::mib(1);

/// The hash domain of a log's state hash.
pub(crate) const LOG_STATE_DOMAIN: &str = "azlin-sync-log-state-v1";

/// Which log: a space, and which one of its logs.
///
/// Implements planning/architecture.md section 5.13 (append logs) and section 5.12 (a link's comment
/// log), section 5.14 (the `system_audit` space).
///
/// Caller: `AppendLog`, `ReadLog`; the `log_append` and `log_get` verbs.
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

/// What a record costs to keep: [`RECORD_OVERHEAD`], its text, its signatures, and the proofs of a person.
///
/// Implements planning/architecture.md section 5.13 (uncompacted bytes count against the account's quota).
///
/// Caller: `AppendLog`; the node, for the rows of `logs`.
pub fn record_size(record: &SignedRecord) -> ByteCount {
    let of_a_person = record.passkeys().iter().fold(0usize, |sum, proof| {
        sum.saturating_add(proof.passkey.as_bytes().len())
            .saturating_add(proof.client_data.as_bytes().len())
            .saturating_add(proof.authenticator_data.as_bytes().len())
            .saturating_add(proof.signature.as_bytes().len())
    });
    RECORD_OVERHEAD
        .saturating_add(ByteCount::of_len(record.text_bytes().len()))
        .saturating_add(ByteCount::of_len(record.signatures().len()))
        .saturating_add(ByteCount::of_len(of_a_person))
}

/// A record as the log keeps and `log_get` returns it: the record, the place that the server gave it and the
/// leader's stamp.
///
/// Implements planning/architecture.md section 5.13 (server-sequenced records) and section 2.16
/// (`logs`).
///
/// Caller: `ReadPage`, `AppendLog::records`, `AppendLog::resume`.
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

/// What an append came to.
///
/// Implements planning/architecture.md section 5.13 (server-sequenced records).
///
/// Caller: `AppendLog::append`; S33 derives `log_appended` from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Appended {
    /// The record stands at this place since now.
    Now(RecordPlace),
    /// The same text stood there before, at this place. Its answer got lost, or it was sent twice.
    Already(RecordPlace),
}

impl Appended {
    /// Where the record stands.
    pub fn place(&self) -> RecordPlace {
        match *self {
            Appended::Now(place) | Appended::Already(place) => place,
        }
    }
}

/// Why an append is refused. A refusal changes nothing. The statuses of planning/architecture.md
/// section 2.5: `QuotaExceeded` is `quota_exceeded` (and the account's devices get the notice), `Author` is
/// `forbidden` or `bad_request`, `OtherLog` and `NoSuchPlace` are `bad_request`, the last two are a fault of
/// the node (`unavailable`).
///
/// Implements planning/architecture.md section 2.5 (limits and statuses) and section 5.13.
///
/// Caller: `AppendLog::append`; SYNC-APPLY maps it to a status.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AppendRefusal {
    /// The record was signed for another log or another space.
    #[error("the record names another log")]
    OtherLog,
    /// Its author may not write here, or did not sign it.
    #[error("{0}")]
    Author(RecordRefused),
    /// The last place that the author says he had read is not in this log: it has another hash, or the log is
    /// not that long. He was shown another log, or he invents a place.
    #[error("the record names the place {named}, which is not in this log")]
    NoSuchPlace {
        /// The number that the record names.
        named: RecordNumber,
    },
    /// The account's uncompacted bytes would pass the cap: the notice tells its devices to compact.
    #[error("the account's append logs are full: compact")]
    QuotaExceeded {
        /// The notice for the account's devices.
        notice: CompactNotice,
    },
    /// The quota is another account's: the node wired the log to the wrong quota.
    #[error("the quota belongs to another account")]
    WrongQuota,
    /// The log has used every sequence number.
    #[error("the log has used every sequence number")]
    SeqExhausted,
}

/// What `log_get` answers.
///
/// Implements planning/architecture.md section 5.13 (`log_get`; records are compacted by clients into
/// packs).
///
/// Caller: `AppendLog::read`; SYNC-CLIENT reads a log with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadPage {
    /// Records from the position asked for, oldest first; `next` is where to continue, `None` when the
    /// page reaches the end of the log (a page with no records is a log with nothing past the
    /// position).
    Records {
        /// The records.
        records: Vec<LoggedRecord>,
        /// The position to continue from.
        next: Option<RecordNumber>,
    },
    /// The position asked for is inside the compacted prefix: those records are in packs now. Read the
    /// packs, then continue from the position after `through`.
    Compacted {
        /// The last compacted sequence number.
        through: RecordNumber,
    },
}

/// How far a log goes, and how far its records lie in packs.
///
/// Implements planning/architecture.md section 2.16 (`logs` is persisted by the node).
///
/// Caller: `AppendLog::resume`; the row of the log that the node keeps beside its records.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Behind {
    /// No record was put into a pack yet: the rows begin with the first one.
    Nothing,
    /// The records up to this place lie in packs. The next record goes on from its running hash.
    Packs {
        /// The last one of them.
        through: RecordPlace,
    },
}

/// Why a log cannot be rebuilt from stored rows.
///
/// Implements planning/architecture.md section 2.16 (`logs` is persisted by the node) and section 1.4
/// rule 11.
///
/// Caller: `AppendLog::resume` (SYNC-APPLY, when it loads the rows of a log or installs a snapshot).
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LogResumeRefusal {
    /// The number does not come after the one before it.
    #[error("record {seq} does not come after the one before it")]
    NotInOrder {
        /// The offending number.
        seq: RecordNumber,
    },
    /// The record was signed for another log.
    #[error("record {seq} names another log")]
    OtherLog {
        /// The offending number.
        seq: RecordNumber,
    },
    /// The running hash of the row is not the one that follows from the rows before it: a row was changed, is
    /// missing, or stands at the wrong place.
    #[error("the rows up to record {seq} are not the ones that were written")]
    OtherRunning {
        /// The offending number.
        seq: RecordNumber,
    },
}

/// One append log: its uncompacted records, the sequence numbers and the compacted prefix.
///
/// Implements planning/architecture.md section 5.13 (`log_append`, `log_get`) and section 2.16
/// (`logs`).
///
/// Caller: SYNC-APPLY (inside the Raft apply path of the node); S33 (events); the chat, audit and
/// mail apps through the verbs.
#[derive(Clone, PartialEq, Eq)]
pub struct AppendLog {
    pub(crate) id: LogId,
    pub(crate) account: AccountId,
    pub(crate) records: BTreeMap<RecordNumber, LoggedRecord>,
    pub(crate) bytes: ByteCount,
    pub(crate) last: Option<RecordPlace>,
    pub(crate) compacted: Option<RecordPlace>,
}

impl fmt::Debug for AppendLog {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "AppendLog(space {}, {} records, {}, last {:?}, compacted {:?})",
            self.id.space,
            self.records.len(),
            self.bytes,
            self.last,
            self.compacted
        )
    }
}

impl AppendLog {
    /// An empty log `id` of `account`.
    pub fn new(id: LogId, account: AccountId) -> AppendLog {
        AppendLog {
            id,
            account,
            records: BTreeMap::new(),
            bytes: ByteCount::ZERO,
            last: None,
            compacted: None,
        }
    }

    /// Rebuilds a log from its stored rows (oldest first): the rows of `logs`, or a snapshot a new
    /// voter installs. The rows are checked, never trusted: the numbers rise, every record names this log, and
    /// each running hash follows from the one before. After a restore the numbers have a gap, so a number
    /// that is missing is no fault by itself. A row that is missing is: the hash after it does not fit.
    pub fn resume(
        id: LogId,
        account: AccountId,
        behind: Behind,
        rows: Vec<LoggedRecord>,
    ) -> Result<AppendLog, LogResumeRefusal> {
        let compacted = match behind {
            Behind::Nothing => None,
            Behind::Packs { through } => Some(through),
        };
        let mut log = AppendLog {
            compacted,
            last: compacted,
            ..AppendLog::new(id, account)
        };
        for row in rows {
            let seq = row.seq;
            if log.last.is_some_and(|last| seq <= last.number) {
                return Err(LogResumeRefusal::NotInOrder { seq });
            }
            if LogId::of(&row.record) != id {
                return Err(LogResumeRefusal::OtherLog { seq });
            }
            if row.record.running(&log.running()) != row.running
                && !mutant!("sync_resume_running_unchecked")
            {
                return Err(LogResumeRefusal::OtherRunning { seq });
            }
            log.bytes = log.bytes.saturating_add(record_size(&row.record));
            log.last = Some(row.place());
            log.records.insert(seq, row);
        }
        Ok(log)
    }

    /// The log's id.
    pub fn id(&self) -> LogId {
        self.id
    }

    /// The account the log belongs to.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// The place of the newest record ever appended (compacted or not); `None` for a log nobody has
    /// appended to. The signed table of the ends of the logs names it.
    pub fn end(&self) -> Option<RecordPlace> {
        self.last
    }

    /// The number of the newest record ever appended; `None` for a log nobody has appended to.
    pub fn last_seq(&self) -> Option<RecordNumber> {
        self.last.map(|last| last.number)
    }

    /// The place of the last record that lies in a pack; `None` when nothing is compacted.
    pub fn compacted_through(&self) -> Option<RecordPlace> {
        self.compacted
    }

    /// The running hash at the end; zeros for a log nobody has appended to.
    fn running(&self) -> Hash48 {
        self.last.map_or(Hash48::ZERO, |last| last.running)
    }

    /// How many uncompacted records the log holds.
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// Whether the log holds no uncompacted record.
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// The bytes the uncompacted records cost (what this log holds against the account's quota).
    pub fn uncompacted_bytes(&self) -> ByteCount {
        self.bytes
    }

    /// The uncompacted records, oldest first (for the rows of `logs`).
    pub fn records(&self) -> impl Iterator<Item = &LoggedRecord> {
        self.records.values()
    }

    /// Appends a record: the next number is its, `at` the leader's stamp. `q` is the account's quota
    /// (shared by all its logs), `who` says whether the author may write here and has signed. See the module
    /// for the checks and their order. A refused append changes nothing.
    pub fn append(
        &mut self,
        r: SignedRecord,
        at: Stamp,
        q: &mut AccountLogQuota,
        who: &dyn SpaceAccess,
    ) -> Result<Appended, AppendRefusal> {
        if q.account() != self.account {
            return Err(AppendRefusal::WrongQuota);
        }
        if LogId::of(&r) != self.id && !mutant!("sync_log_other_log_accepted") {
            return Err(AppendRefusal::OtherLog);
        }
        if !mutant!("sync_log_author_unchecked") {
            who.check_record(&r).map_err(AppendRefusal::Author)?;
        }
        if let Some(place) = self.place_of(&r) {
            return Ok(Appended::Already(place));
        }
        if let BeforeRecord::At { place } = r.text().before {
            if !self.has(place) && !mutant!("sync_log_place_unchecked") {
                return Err(AppendRefusal::NoSuchPlace {
                    named: place.number,
                });
            }
        }
        let seq = match self.last {
            None => RecordNumber::FIRST,
            Some(last) => match last.number.next() {
                Some(next) if mutant!("sync_log_seq_skips") => match next.next() {
                    Some(skipped) => skipped,
                    None => return Err(AppendRefusal::SeqExhausted),
                },
                Some(next) => next,
                None => return Err(AppendRefusal::SeqExhausted),
            },
        };
        let size = record_size(&r);
        // The last step that can refuse: after it nothing fails, so a refusal changed nothing.
        let charged = if mutant!("sync_log_quota_per_log") {
            q.charge_counting(size, self.bytes)
        } else {
            q.charge(size)
        };
        if let Err(notice) = charged {
            return Err(AppendRefusal::QuotaExceeded { notice });
        }
        let row = LoggedRecord {
            seq,
            at,
            running: r.running(&self.running()),
            record: r,
        };
        let place = row.place();
        self.bytes = self.bytes.saturating_add(size);
        self.last = Some(place);
        self.records.insert(seq, row);
        Ok(Appended::Now(place))
    }

    /// Where a record with this very text stands. The text names the last place that its author had read, so
    /// two messages with the same words have two texts as soon as he has read the first one. Only records after
    /// that place can be the same one.
    fn place_of(&self, r: &SignedRecord) -> Option<RecordPlace> {
        if mutant!("sync_log_twice_stands_twice") {
            return None;
        }
        let from = match r.text().before {
            BeforeRecord::First => RecordNumber::FIRST,
            BeforeRecord::At { place } => place.number,
        };
        self.records
            .range(from..)
            .map(|(_, row)| row)
            .find(|row| row.record.text_bytes() == r.text_bytes())
            .map(LoggedRecord::place)
    }

    /// Whether a place is in this log. Of a record that lies in a pack only the last one is known here, and
    /// the others are believed: a device that was off has read them.
    pub(crate) fn has(&self, place: RecordPlace) -> bool {
        match self.compacted {
            Some(through) if place.number < through.number => true,
            Some(through) if place.number == through.number => place == through,
            Some(_) | None => self
                .records
                .get(&place.number)
                .is_some_and(|row| row.running == place.running),
        }
    }

    /// Reads from `from` (inclusive): up to `limit` records (never more than [`READ_PAGE_MAX`]; a
    /// `limit` of 0 counts as 1) within `max_bytes` (never more than [`READ_PAGE_BYTES`]), oldest first,
    /// and always at least one record when there is one, so that a reader that follows `next` always
    /// advances. A `from` inside the compacted prefix is answered `Compacted`.
    pub fn read(&self, from: RecordNumber, limit: u16, max_bytes: ByteCount) -> ReadPage {
        if let Some(RecordPlace {
            number: through, ..
        }) = self.compacted
        {
            if from <= through && !mutant!("sync_read_compacted_as_empty") {
                return ReadPage::Compacted { through };
            }
        }
        let limit = if mutant!("sync_read_count_unbounded") {
            usize::from(limit)
        } else {
            usize::from(limit.clamp(1, READ_PAGE_MAX))
        };
        let budget = if max_bytes > READ_PAGE_BYTES {
            READ_PAGE_BYTES
        } else {
            max_bytes
        };
        let mut records: Vec<LoggedRecord> = Vec::new();
        let mut bytes = ByteCount::ZERO;
        let mut next = None;
        for (seq, logged) in self.records.range(from..) {
            let size = record_size(&logged.record);
            let over_bytes = !records.is_empty()
                && bytes.saturating_add(size) > budget
                && !mutant!("sync_read_bytes_unbounded");
            if records.len() >= limit || over_bytes {
                next = Some(*seq);
                break;
            }
            bytes = bytes.saturating_add(size);
            records.push(logged.clone());
        }
        ReadPage::Records { records, next }
    }

    /// A hash of the whole state: the log's id and account, how far it goes and lies in packs, and every
    /// uncompacted record. Two replicas that applied the same entries have the same hash. It reads
    /// every record: it is for snapshots and checks, not for the request path.
    pub fn state_hash(&self) -> Hash48 {
        let log = match self.id.log {
            WhichLog::Named { log } => {
                let mut name = vec![1];
                name.extend_from_slice(log.as_bytes());
                name
            }
            WhichLog::Orders => vec![2],
        };
        let (last, compacted) = (tagged(self.last), tagged(self.compacted));
        // `usize` fits `u64` on every supported target (the assertion in azlin-seams).
        let count = (self.records.len() as u64).to_be_bytes();
        let mut hash = Hash48Writer::new(LOG_STATE_DOMAIN);
        hash.part(self.id.space.as_bytes());
        hash.part(&log);
        hash.part(self.account.as_bytes());
        hash.part(&last);
        hash.part(&compacted);
        hash.part(&count);
        for row in self.records.values() {
            hash.part(&row.seq.get().to_be_bytes());
            hash.part(&row.at.as_secs().to_be_bytes());
            // The text stands in the running hash.
            hash.part(row.running.as_bytes());
            hash.part(row.record.signatures());
            hash.part(&(row.record.passkeys().len() as u64).to_be_bytes());
            for proof in row.record.passkeys() {
                hash.part(proof.passkey.as_bytes());
                hash.part(proof.client_data.as_bytes());
                hash.part(proof.authenticator_data.as_bytes());
                hash.part(proof.signature.as_bytes());
            }
        }
        hash.finish()
    }
}

/// An optional place as a tag byte (1 when there is one, 0 when there is none), 8 bytes of its number and 48
/// of its hash: the absence has its own spelling.
fn tagged(place: Option<RecordPlace>) -> Vec<u8> {
    let (tag, number, running) = match place {
        Some(place) => (1, place.number.get(), place.running),
        None => (0, 0, Hash48::ZERO),
    };
    let mut out = vec![tag];
    out.extend_from_slice(&number.to_be_bytes());
    out.extend_from_slice(running.as_bytes());
    out
}
