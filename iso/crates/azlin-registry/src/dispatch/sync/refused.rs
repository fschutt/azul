//! Why an order about files, logs, locks or holds is not done.
//!
//! A refusal changes nothing. It says what the device needs for the next try: the head that is there now, the key that counts now, the names of
//! the objects that are missing.

use azlin_contract::ReadOnlyWhy;
use azlin_regbase::ObjectName;
use azlin_seams::{ByteCount, Epoch, RestoreEpoch, Span};
use azlin_wire::body::Body;
use azlin_wire::head::Header;
use azlin_wire::ids::{HeadHash, HeadNumber};
use azlin_wire::refuse::{
    BadRequest, Conflict, Forbidden, Lost, Missing, NotFound, ObjectNames, QuotaExceeded,
    QuotaLine, Refusal as WireRefusal, RetryAfter, RightPlaces, WhyBad, WhyForbidden, WhyWait,
};
use azlin_wire::values::{Amount, List, Setting, Wait};
use azlin_wire::verbs::HeadNow;

use crate::apply::{Code, Refusal, TimeNotAgreed};
use crate::check::{AccountSays, Places};
use crate::dispatch::spaces::refused::A_MINUTE;

/// The head as it is now, with its value. The device merges its changes into it and tries again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeadIs {
    /// The newest restore that touched the space.
    pub restores: RestoreEpoch,
    /// `None`: nobody has written one yet.
    pub at: Option<(HeadNumber, HeadHash)>,
    pub value: Vec<u8>,
}

impl HeadIs {
    #[must_use]
    pub const fn now(&self) -> HeadNow {
        let restores = self.restores;
        match self.at {
            None => HeadNow::Never { restores },
            Some((number, hash)) => HeadNow::At {
                number,
                hash,
                restores,
            },
        }
    }
}

/// Why nobody takes a record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadRecord {
    /// It is not written in the one form that a record has.
    Text,
    /// It belongs to another space or another log than the message says.
    OtherLog,
    /// The message is for another kind of record. Example: the end of a hold came with the message that deletes.
    OtherMessage,
    /// It comes after a record that this log does not have, or that is only in a pack by now. The device reads the log and signs again.
    NoSuchPlace,
    /// Only the group itself writes as the group.
    ByTheGroup,
    /// The pack does not have the records that it is said to have, or it does not begin where the last one ended.
    Pack,
    /// The time of a lock is over already, or it is more than ten years away.
    LockTime,
}

/// Why somebody may not write a record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotHis {
    /// The space does not know him.
    Stranger,
    /// He may do less than this. Example: somebody who reads wants to delete.
    Role,
    /// The signature is not the one of his device, or the device was taken out.
    Signature,
    /// An order like this one needs a person at the keyboard: the answer of a passkey that stands in his list.
    NoPerson,
}

/// Why an order is not done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoSync {
    /// The account has no such space. It is the same answer as for a space of somebody else.
    NoSpace,
    /// Another device was faster.
    OtherHead(HeadIs),
    /// The space has another key by now.
    OtherKey {
        newest: Epoch,
    },
    /// The new head needs objects that are not there. Their names rise.
    MissingObjects(Vec<ObjectName>),
    /// The value of the head names no entry, or the entry is not among the objects that the head needs.
    BadHead,
    /// The author names places of the two signed lists that are not in them now.
    OldPlaces(Places),
    NotHis(NotHis),
    Record(BadRecord),
    /// The logs of the account have no more room, not even for somebody who has no record there. The devices pack old records, then there is room again.
    LogsFull {
        used: ByteCount,
        most: ByteCount,
    },
    /// He has used his share of the room for the logs. Others can still write.
    LogsOfOne {
        used: ByteCount,
        most: ByteCount,
    },
    /// He has written too many heads in a short time.
    TooManyHeads {
        wait: Span,
    },
    /// The operator is setting the files of the space back, so nobody writes a new head in these seconds.
    BeingSetBack {
        wait: Span,
    },
    /// The servers do not agree on the time, so no order can begin to wait.
    TimeNotAgreed,
    /// The space has as many logs as a new key can name.
    TooManyLogs,
    /// The account lets no object go now. Example: somebody used its recovery code, and nothing may be erased before that is cleared up.
    Account(AccountSays),
    /// The space never had this head, or its time was over.
    NoSuchHead,
    /// There is no restore with this number.
    NoSuchRestore,
    /// The number of the restore is not above that of every other one, or another restore has it.
    OtherRestore {
        newest: RestoreEpoch,
    },
    /// The record of the restore says something else than the message.
    BadRestore,
    /// The order is about an object that may still come out of the copy: the storage was lost, and its files are being written back.
    OnTheWay,
}

impl From<TimeNotAgreed> for NoSync {
    fn from(_: TimeNotAgreed) -> NoSync {
        NoSync::TimeNotAgreed
    }
}

impl NoSync {
    /// The refusal of the protocol, and its body.
    #[must_use]
    pub fn told(&self) -> (WireRefusal, Vec<u8>) {
        let conflict = |with| WireRefusal::from(Conflict { with });
        let missing = |what| WireRefusal::from(NotFound { what });
        let forbidden = |why| WireRefusal::from(Forbidden { why });
        let bad = |why| WireRefusal::from(BadRequest { why });
        let plain = match self {
            NoSync::OtherHead(head) => {
                let refusal = conflict(Lost::Head { head: head.now() });
                return (refusal, head.value.clone());
            }
            NoSync::MissingObjects(names) => return missing_objects(names),
            NoSync::NoSpace => missing(Missing::Space),
            NoSync::OtherKey { newest } => conflict(Lost::KeyEpoch { epoch: *newest }),
            NoSync::OldPlaces(places) => match places.team {
                Some(team) => {
                    let space = places.space.map_or(Setting::Unset, Setting::Is);
                    conflict(Lost::Right {
                        places: RightPlaces { team, space },
                    })
                }
                None => bad(WhyBad::NotAllowed),
            },
            NoSync::NotHis(why) => forbidden(match why {
                NotHis::Stranger | NotHis::Role => WhyForbidden::Role,
                NotHis::Signature => WhyForbidden::EntrySignature,
                NotHis::NoPerson => WhyForbidden::NoPerson,
            }),
            NoSync::Record(BadRecord::Text) => bad(WhyBad::Body),
            NoSync::Record(BadRecord::NoSuchPlace) => missing(Missing::Log),
            NoSync::Record(
                BadRecord::OtherLog
                | BadRecord::OtherMessage
                | BadRecord::ByTheGroup
                | BadRecord::Pack
                | BadRecord::LockTime,
            )
            | NoSync::BadHead
            | NoSync::BadRestore => bad(WhyBad::NotAllowed),
            NoSync::LogsFull { used, most } => quota(QuotaLine::Logs, used.get(), most.get()),
            NoSync::LogsOfOne { used, most } => quota(QuotaLine::LogsOfOne, used.get(), most.get()),
            NoSync::TooManyLogs => {
                let most = u64::from(azlin_wire::limits::LOG_ENDS_MOST);
                quota(QuotaLine::Logs, most, most)
            }
            NoSync::TooManyHeads { wait } => later(*wait, WhyWait::Questions),
            NoSync::BeingSetBack { wait } => later(*wait, WhyWait::SetBack),
            NoSync::TimeNotAgreed => later(UNTIL_SOMEBODY_LOOKS, WhyWait::Time),
            NoSync::Account(AccountSays::ReadOnly(ReadOnlyWhy::Unpaid)) => {
                forbidden(WhyForbidden::Unpaid)
            }
            NoSync::Account(
                AccountSays::ReadOnly(_) | AccountSays::Banned | AccountSays::Closed,
            ) => forbidden(WhyForbidden::ReadOnly),
            NoSync::NoSuchHead => missing(Missing::Head),
            NoSync::NoSuchRestore => missing(Missing::Restore),
            NoSync::OtherRestore { newest } => conflict(Lost::Restore { newest: *newest }),
            NoSync::OnTheWay => WireRefusal::from(RetryAfter {
                wait: A_MINUTE,
                why: WhyWait::SetBack,
            }),
        };
        (plain, Vec::new())
    }
}

/// As many names as an answer can hold. A head names no more than that.
fn missing_objects(names: &[ObjectName]) -> (WireRefusal, Vec<u8>) {
    let refusal = WireRefusal::from(NotFound {
        what: Missing::Object,
    });
    let body = List::new(names.to_vec())
        .map(|names| ObjectNames { names })
        .filter(|names| names.check().is_ok())
        .and_then(|names| names.encode().ok());
    match body {
        Some(body) => (refusal, body),
        // no names at all, or too many of them: a head cannot ask for either
        None => (
            BadRequest {
                why: WhyBad::NotAllowed,
            }
            .into(),
            Vec::new(),
        ),
    }
}

/// When the servers do not know the time, somebody has to look after their clocks.
const UNTIL_SOMEBODY_LOOKS: Span = Span::minutes(5);

const LONGEST: Wait = match Wait::new(Wait::MOST) {
    Some(wait) => wait,
    None => panic!("the longest wait is no wait"),
};

fn later(wait: Span, why: WhyWait) -> WireRefusal {
    let wait = wait.as_secs().max(1).saturating_mul(1_000);
    RetryAfter {
        wait: Wait::new(wait).unwrap_or(LONGEST),
        why,
    }
    .into()
}

fn quota(line: QuotaLine, used: u64, limit: u64) -> WireRefusal {
    QuotaExceeded {
        line,
        used: Amount::of(used),
        limit: Amount::of(limit),
    }
    .into()
}

impl Refusal for NoSync {
    fn code(&self) -> Code {
        self.told().0.status()
    }

    fn reason(&self) -> &'static str {
        match self {
            NoSync::NoSpace => "no_such_space",
            NoSync::OtherHead(_) => "another_head",
            NoSync::OtherKey { .. } => "another_key",
            NoSync::MissingObjects(_) => "objects_missing",
            NoSync::BadHead => "head_names_no_entry",
            NoSync::OldPlaces(_) => "lists_went_on",
            NoSync::NotHis(why) => match why {
                NotHis::Stranger => "author_unknown",
                NotHis::Role => "author_may_not",
                NotHis::Signature => "signature_does_not_hold",
                NotHis::NoPerson => "no_person",
            },
            NoSync::Record(why) => match why {
                BadRecord::Text => "no_record",
                BadRecord::OtherLog => "record_of_another_log",
                BadRecord::OtherMessage => "record_of_another_message",
                BadRecord::NoSuchPlace => "no_such_place",
                BadRecord::ByTheGroup => "record_of_the_group",
                BadRecord::Pack => "pack_without_the_records",
                BadRecord::LockTime => "lock_time_not_possible",
            },
            NoSync::LogsFull { .. } => "logs_full",
            NoSync::LogsOfOne { .. } => "share_of_the_logs_used",
            NoSync::TooManyHeads { .. } => "too_many_heads",
            NoSync::BeingSetBack { .. } => "files_are_set_back_now",
            NoSync::TimeNotAgreed => "time_not_agreed",
            NoSync::TooManyLogs => "too_many_logs",
            NoSync::Account(why) => why.reason(),
            NoSync::NoSuchHead => "no_such_head",
            NoSync::NoSuchRestore => "no_such_restore",
            NoSync::OtherRestore { .. } => "another_restore",
            NoSync::BadRestore => "bad_restore",
            NoSync::OnTheWay => "files_come_back",
        }
    }

    /// Nobody shows a token with these orders.
    fn spent_nothing(&self) -> bool {
        true
    }
}
