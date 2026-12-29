//! The logs inside a space, for small things that come often, such as the messages of a conversation: `log_append`, `log_read`.
//!
//! The metadata group numbers the records. A device that reads them all into a pack says so in `pack_commit` ([`crate::verbs::Covers`]), and the
//! records are gone from the group.

use azlin_contract::native::Verb;
use azlin_regbase::{DeviceId, LeaderTime, SpaceId};

use crate::{
    body::BodyLength,
    head::Header,
    ids::{LogName, RecordNumber},
    limits::{RECORDS_BODY_MOST, RECORDS_MOST},
    question::{Answer, Ask},
    values::{List, RecordBytes, RecordCount, Signatures},
    verbs::data::Rest,
};

header! {
    /// One record, as its author made it.
    Record {
        1 must author: DeviceId,
        2 must sealed: RecordBytes,
        /// Over `azlin_sync_node::record_preimage`: the log, the author and the sealed bytes.
        3 must signatures: Signatures,
    }
}

// ---- log_append ----

header! {
    /// Adds a record to a log. The body is a [`Record`].
    LogAppend {
        1 must space: SpaceId,
        2 must log: LogName,
    }
}

header! {
    LogAppendAnswer {
        1 must number: RecordNumber,
        2 must time: LeaderTime,
    }
}

impl Ask for LogAppend {
    const VERB: Verb = Verb::LogAppend;
    type Answer = LogAppendAnswer;

    fn body(&self) -> BodyLength {
        BodyLength::UpTo(Record::MOST)
    }
}

impl Answer for LogAppendAnswer {}

// ---- log_read ----

header! {
    /// Reads a log. A log that nobody has written to has no records, and that is no error.
    LogRead {
        1 must space: SpaceId,
        2 must log: LogName,
        3 must from: RecordNumber,
        4 must most: RecordCount,
    }
}

choice! {
    /// What a node has from a place of a log on.
    #[derive(Copy)]
    LogPage {
        /// The body is a [`Records`].
        1 Records { rest: Rest },
        /// The records up to this one lie in packs now. The device reads them there and asks again for the ones after it.
        2 InPacks { through: RecordNumber },
    }
}

header! {
    LogReadAnswer {
        1 must page: LogPage,
    }
}

header! {
    /// A record with the number and the time that the metadata group gave it.
    LoggedRecord {
        1 must number: RecordNumber,
        2 must time: LeaderTime,
        3 must record: Record,
    }
}

header! {
    /// The body of the answer to `log_read`.
    Records {
        1 must records: List<LoggedRecord, 0, RECORDS_MOST>,
    }
}

impl Ask for LogRead {
    const VERB: Verb = Verb::LogRead;
    type Answer = LogReadAnswer;
}

impl Answer for LogReadAnswer {
    fn body(&self) -> BodyLength {
        match self.page {
            LogPage::Records { .. } => BodyLength::UpTo(RECORDS_BODY_MOST),
            LogPage::InPacks { .. } => BodyLength::None,
        }
    }
}

const _: () = assert!(
    LoggedRecord::MOST < RECORDS_BODY_MOST,
    "the longest record does not fit into an answer, so nobody could ever read it"
);
