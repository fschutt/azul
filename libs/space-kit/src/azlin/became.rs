//! What became of a record that was sent.

use azlin_client::NotDone;
use azlin_contract::native::Status;
use azlin_regbase::RecordNumber;
use azul_storage::DriveError;

use super::way::NoAnswer;

/// What became of a record that was sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Became {
    /// A server says that it is in the log. Only the log itself proves it.
    There { number: RecordNumber },
    /// The storage did not take it, because the space has another key by now, or another entry about who may write. The device reads the lists, and seals
    /// the message again when it still may.
    ListsWentOn(DriveError),
    /// The right of this device has ended.
    NoRight,
    /// It may be in the log.
    NobodyKnows(DriveError),
    /// It is not in the log because of this attempt, and it can be sent later.
    NotDone(DriveError),
}

pub(super) fn became(said: Result<RecordNumber, NoAnswer>) -> Became {
    let why = match said {
        Ok(number) => return Became::There { number },
        Err(why) => why,
    };
    match &why {
        NoAnswer::Asked(NotDone::NoRightAnyMore) => Became::NoRight,
        NoAnswer::Asked(NotDone::Refused(refusal)) => match refusal.to_show().status() {
            Status::Conflict | Status::Forbidden | Status::Revoked | Status::NotFound => Became::ListsWentOn(why.into()),
            Status::Ok
            | Status::BadRequest
            | Status::NotSealed
            | Status::QuotaExceeded
            | Status::ClientTooOld
            | Status::UnsupportedVerb
            | Status::Locked
            | Status::MapStale
            | Status::Overloaded
            | Status::Lagging
            | Status::RetryAfter
            | Status::NotReady => Became::NotDone(why.into()),
        },
        NoAnswer::Asked(NotDone::NoNode(_) | NotDone::NoMapYet | NotDone::Map(_) | NotDone::Later { .. } | NotDone::NoWord(_)) | NoAnswer::Here(_) => Became::NotDone(why.into()),
        NoAnswer::Asked(NotDone::NoAnswer(_) | NotDone::Unknown(_) | NotDone::Stopped | NotDone::Disk(_)) | NoAnswer::Odd(_) => Became::NobodyKnows(why.into()),
    }
}
