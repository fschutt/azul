//! What an answer of the storage client is for the drive above it.
//!
//! The sync decides by the kind of an error. With [`DriveError::Transport`] it works on with the copy of this device and tries again
//! later. A full account lets a smaller file through. Everything that a person has to know stays an error until something changes.

use azlin_client::{Claimed, Lost, NoLink, NotDone};
use azlin_contract::native::Status;
use azlin_known::Why;
use azlin_space_log::{EntryNumber, Unknown};
use azlin_wire::refuse::Refusal;
use azul_storage::{AzlinError, DriveError, ServiceError};

/// Why the storage did not do something with `key`, in the words that every drive uses. The logs of a space (`libs/space-kit`) ask the same
/// client and answer with it too, so an app sees one kind of error for one kind of answer.
pub fn not_done(key: &str, why: NotDone) -> DriveError {
    match why {
        NotDone::Refused(refusal) | NotDone::NoNode(NoLink::Refused(refusal)) => refused(key, &refusal),
        NotDone::NoNode(NoLink::TurnedAway(status)) => by_status(key, status),
        NotDone::Later { why, .. } => DriveError::Transport(why.to_ask_next().status().name().to_string()),
        NotDone::NoRightAnyMore => DriveError::Denied {
            message: NotDone::NoRightAnyMore.to_string(),
        },
        NotDone::NoAnswer(Lost::Odd | Lost::TooLong) | NotDone::Map(_) => DriveError::Protocol(why.to_string()),
        NotDone::Disk(_) => DriveError::Io(why.to_string()),
        NotDone::Stopped => DriveError::Cancelled,
        NotDone::NoNode(
            NoLink::NoneKnown
            | NoLink::OtherNode
            | NoLink::NoProof(_)
            | NoLink::Silent
            | NoLink::Full
            | NoLink::OtherVersion
            | NoLink::Ended
            | NoLink::NoCredential
            | NoLink::Network(_)
            | NoLink::BadAddress,
        )
        | NotDone::NoAnswer(Lost::Late | Lost::Ended | Lost::Cut | Lost::NotSaid | Lost::Earlier)
        | NotDone::Unknown(_)
        | NotDone::NoWord(_)
        | NotDone::NoMapYet => DriveError::Transport(why.to_string()),
    }
}

fn refused(key: &str, why: &Claimed<Refusal>) -> DriveError {
    by_status(key, why.to_ask_next().status())
}

fn by_status(key: &str, status: Status) -> DriveError {
    let service = |http: u16, code: AzlinError| {
        DriveError::service(ServiceError {
            status: http,
            code: status.name().to_string(),
            azlin_error: Some(code),
            ..ServiceError::default()
        })
    };
    match status {
        Status::QuotaExceeded => service(507, AzlinError::QuotaExceeded),
        Status::ClientTooOld | Status::UnsupportedVerb => service(426, AzlinError::ClientTooOld),
        Status::Conflict => DriveError::Conflict { key: key.to_string() },
        Status::NotFound => DriveError::NotFound { key: key.to_string() },
        Status::Forbidden | Status::Revoked | Status::Locked => DriveError::Denied {
            message: format!("the storage server refused it: {}", status.name()),
        },
        Status::Ok | Status::BadRequest | Status::NotSealed => {
            DriveError::Protocol(format!("the storage server answered {} to \"{key}\"", status.name()))
        }
        Status::MapStale | Status::Overloaded | Status::Lagging | Status::RetryAfter | Status::NotReady => {
            DriveError::Transport(format!("the storage server is busy: {}", status.name()))
        }
    }
}

/// Why something that was stored does not open here.
pub(super) fn not_opened(key: &str, why: Why) -> DriveError {
    match why {
        Why::Unreadable | Why::TooLong { .. } => DriveError::Corrupt {
            key: key.to_string(),
            reason: why.to_string(),
        },
        Why::Refused | Why::Failed(_) | Why::Ended { .. } | Why::NoAnswer => DriveError::Transport(why.to_string()),
    }
}

/// Why an entry of the log could not be judged.
///
/// Something that can be there later is an error of the network for the drive above: it goes on with the copy of this device.
pub(super) fn not_judged(number: EntryNumber, why: Unknown) -> DriveError {
    let says = format!("entry {number} of the space: {why}");
    match why {
        Unknown::NotRead(Why::Refused | Why::Failed(_) | Why::Ended { .. } | Why::NoAnswer)
        | Unknown::Author { .. }
        | Unknown::Waiting { .. }
        | Unknown::Members(_) => DriveError::Transport(says),
        Unknown::Newer { .. } => DriveError::Unsupported(says),
        Unknown::NotRead(Why::Unreadable | Why::TooLong { .. })
        | Unknown::HeadValue
        | Unknown::Missing
        | Unknown::Unreadable
        | Unknown::Flaw(_)
        | Unknown::Note
        | Unknown::TooFar => DriveError::Protocol(says),
    }
}
