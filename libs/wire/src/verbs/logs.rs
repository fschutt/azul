//! The logs inside a space, for small things that come often, such as the messages of a conversation: `log_append`, `log_get`. The log of orders is one of
//! them: who deleted, locked or held what.
//!
//! The metadata group numbers the records. Each place of a log has a running hash over everything before it, and a record names the last place that its
//! author had read. So a record that a server leaves out, repeats or puts in is noticed by whoever reads a later one.
//!
//! A device that reads the records of a log into a pack says so with a record of its own (`TidyUp`), and the records are gone from the group.

use azlin_contract::native::{Right, Verb};
use azlin_regbase::{LeaderTime, SpaceId};
use azlin_seams::{Epoch, Hash48};

use crate::{
    bad::Bad,
    body::{Body, BodyLength},
    head::Header,
    ids::{Again, LogName, PasskeyProof, RecordNumber},
    limits::{
        COSIGNERS_MOST, LOG_APPEND_MOST, LOG_ENDS_BODY_MOST, RECORDS_BODY_MOST, RECORDS_MOST,
    },
    question::{Answer, Ask},
    values::{List, RecordBytes, RecordCount, Setting, Signatures},
    verbs::{chain::GuestPlaces, data::Rest},
};

header! {
    /// One record, as its author made it.
    Record {
        /// What the signatures are over, `azlin_sync_node::record::RecordText` under `azlin-log-record-v2`: the space, the log, the author, the place that he
        /// had read, and the message or the order.
        1 must text: RecordBytes,
        2 must signatures: Signatures,
        /// For an order that needs a person at the keyboard. Each passkey signs the hash of `text`.
        3 must passkeys: List<PasskeyProof, 0, COSIGNERS_MOST>,
    }
}

// ---- log_append ----

words! {
    /// What somebody adds to a log. The node looks at it before it reads the record, and refuses a record that is something else.
    LogEntryKind {
        1 Message,
        /// The word that a pack has all records up to a place now, so the node deletes them in the log. Whoever may only comment may not say it.
        2 TidyUp,
    }
}

header! {
    /// Adds a record to a log. The body is a [`Record`]. An order does not come this way: it is the body of `object_delete`, `object_restore`, `lock_set` or
    /// `hold_set`.
    LogAppend {
        1 must space: SpaceId,
        2 must log: LogName,
        3 must kind: LogEntryKind,
    }
}

header! {
    /// Where the record stands.
    LogAppendAnswer {
        1 must number: RecordNumber,
        2 must time: LeaderTime,
        /// The running hash at this place. The device computes it too, from the records that it has read.
        3 must running: Hash48,
        /// `Already` when these same bytes stood there before. A message whose answer got lost does not stand there twice.
        4 must again: Again,
    }
}

impl Ask for LogAppend {
    const VERB: Verb = Verb::LogAppend;
    type Answer = LogAppendAnswer;

    fn right(&self) -> Right {
        match self.kind {
            LogEntryKind::Message => Right::Append,
            LogEntryKind::TidyUp => Right::Change,
        }
    }

    fn body(&self) -> BodyLength {
        BodyLength::UpTo(LOG_APPEND_MOST)
    }
}

impl Answer for LogAppendAnswer {}

// ---- log_get ----

choice! {
    /// Which records.
    #[derive(Copy)]
    RecordsOf {
        1 Named { log: LogName },
        /// The log of comments that a link names. Whoever has only the link may read this one and no other.
        2 Comments { log: LogName },
        /// The log of orders. The managers of the space read it, and the admins of the account.
        3 Orders,
    }
}

choice! {
    /// What `log_get` reads.
    #[derive(Copy)]
    LogWanted {
        /// The body of the answer is [`Records`].
        1 Records { of: RecordsOf, from: RecordNumber, most: RecordCount },
        /// How far each log of the space goes now, signed by the metadata group. A device that makes a new key for the space asks for it. The body is
        /// `azlin_chain::Signed<SignedEnds>`. The server takes every log of the space that has a record, also one in which nothing happened for years. With
        /// a log left out, a reader could not tell whether a record in it came before or after the new key.
        2 Ends,
        /// The same table as it stood when this key was made. A reader compares: what somebody who was removed wrote behind an end counts for nobody.
        3 SignedEnds { key_epoch: Epoch },
        /// How far the author of this key had read in the team log of each guest's account. A device that sees that a guest has left his account since then
        /// makes the next key. It takes the list only when its hash is the one in the entry of the key.
        4 GuestsOfKey { key_epoch: Epoch },
    }
}

header! {
    /// Reads a log, how far all of them go, or how far the logs of the guests were read. A log that nobody has written to has no records, and that is no error.
    LogGet {
        1 must space: SpaceId,
        2 must what: LogWanted,
    }
}

choice! {
    /// What a node has.
    #[derive(Copy)]
    LogPage {
        /// The body is a [`Records`].
        1 Records { rest: Rest },
        /// The records up to this one lie in packs now. The device reads them there and asks again for the ones after it.
        2 InPacks { through: RecordNumber },
        /// The body is the table with its signature.
        3 Ends,
        /// There was no log with a record when this key was made, or the key is the first one.
        4 NoEnds,
        /// The body is a [`GuestPlaces`], byte for byte as it came with the key.
        5 Guests,
        /// The space had no guest when this key was made. When the entry of the key names a list, this server has lost it, and the device asks another one.
        6 NoGuests,
    }
}

header! {
    LogGetAnswer {
        1 must page: LogPage,
    }
}

header! {
    /// A record with what the metadata group says about it. Nothing of that is signed: the running hash of the next record covers the order.
    LoggedRecord {
        1 must number: RecordNumber,
        2 must time: LeaderTime,
        3 must record: Record,
        /// Only for an order to erase: when it ended without effect, because whoever gave it could not give it any more when its time had come.
        /// Example: Bob orders on Friday that all files are erased, and on Saturday somebody takes him out of the space. On Sunday nothing is erased,
        /// and the window shows it in one line. `Unset`: the order counts, still waits or was stopped, or the record is no such order.
        4 must without_effect: Setting<LeaderTime>,
    }
}

header! {
    /// The body of the answer to `log_get`, in the order of the numbers.
    Records {
        1 must records: List<LoggedRecord, 0, RECORDS_MOST>,
    }
}

impl Body for Records {
    fn check(&self) -> Result<(), Bad> {
        let records = self.records.as_slice();
        if records.is_sorted_by(|one, next| one.number < next.number) {
            Ok(())
        } else {
            Err(Bad::NotAllowed { field: "records" })
        }
    }
}

impl Ask for LogGet {
    const VERB: Verb = Verb::LogGet;
    type Answer = LogGetAnswer;

    fn right(&self) -> Right {
        match self.what {
            LogWanted::Records {
                of: RecordsOf::Comments { .. },
                ..
            } => Right::Append,
            LogWanted::Records {
                of: RecordsOf::Orders,
                ..
            } => Right::Manage,
            LogWanted::Records {
                of: RecordsOf::Named { .. },
                ..
            }
            | LogWanted::Ends
            | LogWanted::SignedEnds { .. }
            | LogWanted::GuestsOfKey { .. } => Right::Read,
        }
    }
}

impl Answer for LogGetAnswer {
    fn body(&self) -> BodyLength {
        match self.page {
            LogPage::Records { .. } => BodyLength::UpTo(RECORDS_BODY_MOST),
            LogPage::Ends => BodyLength::UpTo(LOG_ENDS_BODY_MOST),
            LogPage::Guests => BodyLength::UpTo(GuestPlaces::MOST),
            LogPage::InPacks { .. } | LogPage::NoEnds | LogPage::NoGuests => BodyLength::None,
        }
    }
}

const _: () = assert!(
    LoggedRecord::MOST < RECORDS_BODY_MOST,
    "the longest record does not fit into an answer, so nobody could ever read it"
);
