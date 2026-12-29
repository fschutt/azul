//! What became of a write on one server: a shard or a piece that this server put on another one's disk, or on its own. Three ends that
//! are never mixed: it is stored, it is not stored (and why), or nobody can say. A write counts toward the copies an object needs only
//! when it is [`Wrote::Stored`], which carries the proof (a shard's receipt, a piece's place). A write that nobody can say anything of
//! may lie on the disk: it is sent again, or goes to another disk, and what it left behind is garbage to be found.

use std::fmt;

use azlin_proto::outcome::{Classified, Failure};
use azlin_proto::placement::names::MapHash;
use azlin_proto::receipt::Receipt;
use azlin_proto::shard::PutReply;

use super::ClusterError;
use crate::s3d::store::StoreError;

/// What became of a write on one server; `T` is what proves that it is there.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use = "a write that nobody looks at may be missing"]
pub enum Wrote<T> {
    /// It is on the disk.
    Stored(T),
    /// It is not there.
    NotStored(NotStored),
    /// It was sent, and no answer said what became of it.
    NotKnown(NotKnown),
}

/// Why a write is surely not on the disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotStored {
    /// Nothing of it left this server: no connection, no such server, a server that is none of this cluster any more.
    NotSent(String),
    /// The server holds a newer map, of this epoch: the write is placed again under that one.
    StaleMap {
        epoch: u64,
        hash: MapHash,
    },
    /// The disk is not the server's, or no place for this position.
    NotCandidate,
    Full,
    /// Not now: the disk's queue is full, the disk failed, the server fetches a newer map.
    Busy(String),
    /// The disk holds other bytes, with this hash, for the same chunk and position.
    Conflict {
        blake3: [u8; 32],
    },
    /// The server refused the request itself: it does not hold together, or its sender may not make it.
    Refused {
        status: u16,
        why: String,
    },
    /// This server's own disk did not take it.
    OwnDisk(String),
    /// There is no way to the disk from here: the map does not have it, or it is not open on this server.
    OutOfReach(String),
}

/// How an answer went missing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotKnown {
    /// None came in time.
    NoAnswer(String),
    /// The connection broke off after the write went out.
    BrokeOff(String),
    /// One came that cannot be read.
    Unreadable(String),
    /// The server failed while it had the write.
    Failed { status: u16, why: String },
}

impl<T> Wrote<T> {
    /// What a request without an answer means for the write that it carried.
    pub fn failed(error: ClusterError) -> Wrote<T> {
        let failure = error.failure();
        match error {
            ClusterError::Unsent(why) => Wrote::NotStored(NotStored::NotSent(why)),
            ClusterError::UnknownNode(node) => {
                Wrote::NotStored(NotStored::NotSent(format!("unknown node {node}")))
            }
            ClusterError::Unreachable(why) => Wrote::NotKnown(NotKnown::BrokeOff(why)),
            ClusterError::Timeout(why) => Wrote::NotKnown(NotKnown::NoAnswer(why)),
            ClusterError::Decode(why) => Wrote::NotKnown(NotKnown::Unreadable(why)),
            ClusterError::Remote(status, why) => match failure {
                Failure::NoAnswer => Wrote::NotKnown(NotKnown::Failed { status, why }),
                Failure::Rejected | Failure::Denied | Failure::Busy | Failure::NotSent => {
                    Wrote::NotStored(NotStored::Refused { status, why })
                }
            },
        }
    }
}

impl Wrote<Receipt> {
    /// What a server's answer to a shard says.
    pub fn answered(reply: PutReply) -> Wrote<Receipt> {
        match reply {
            PutReply::Stored(receipt) => Wrote::Stored(receipt),
            PutReply::StaleMap { epoch, hash } => {
                Wrote::NotStored(NotStored::StaleMap { epoch, hash })
            }
            PutReply::NotCandidate => Wrote::NotStored(NotStored::NotCandidate),
            PutReply::Full => Wrote::NotStored(NotStored::Full),
            PutReply::Busy(why) => Wrote::NotStored(NotStored::Busy(why)),
            PutReply::Conflict { blake3 } => Wrote::NotStored(NotStored::Conflict { blake3 }),
        }
    }

    /// What this server's own shard store says, as [`super::shards::put_reply`] gives it: a request that does not hold together has no
    /// answer there.
    pub fn here(reply: Result<PutReply, String>) -> Wrote<Receipt> {
        match reply {
            Ok(reply) => Wrote::answered(reply),
            Err(why) => Wrote::NotStored(NotStored::OwnDisk(why)),
        }
    }
}

impl<T> From<Result<T, StoreError>> for Wrote<T> {
    /// What this server's own block store says of a piece. One whose write failed has no place, so nothing can count on it.
    fn from(put: Result<T, StoreError>) -> Wrote<T> {
        match put {
            Ok(place) => Wrote::Stored(place),
            Err(error) => Wrote::NotStored(NotStored::OwnDisk(error.to_string())),
        }
    }
}

impl NotStored {
    /// Whether the same disk may take the same write in a moment. One that has no place for it, or holds other bytes, says the same
    /// again.
    #[must_use]
    pub const fn again(&self) -> Again {
        match self {
            NotStored::NotSent(_)
            | NotStored::Busy(_)
            | NotStored::Refused { .. }
            | NotStored::OwnDisk(_) => Again::SameDisk,
            NotStored::NotCandidate
            | NotStored::Full
            | NotStored::Conflict { .. }
            | NotStored::OutOfReach(_) => Again::OtherDisk,
            NotStored::StaleMap { .. } => Again::NewerMap,
        }
    }

    /// Whether the disk would take another shard now, or none at all: then nobody asks it again in the same pass.
    #[must_use]
    pub const fn others(&self) -> Others {
        match self {
            NotStored::StaleMap { .. }
            | NotStored::NotCandidate
            | NotStored::Full
            | NotStored::OutOfReach(_) => Others::RefusedToo,
            NotStored::NotSent(_)
            | NotStored::Busy(_)
            | NotStored::Conflict { .. }
            | NotStored::Refused { .. }
            | NotStored::OwnDisk(_) => Others::MayGo,
        }
    }
}

/// What a refused shard says about the others for the same disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Others {
    MayGo,
    RefusedToo,
}

/// Where a write that is not stored goes next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Again {
    SameDisk,
    OtherDisk,
    /// Every disk was chosen under the old map: the whole chunk is placed again.
    NewerMap,
}

impl fmt::Display for NotStored {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotStored::NotSent(why) => write!(f, "not sent: {why}"),
            NotStored::StaleMap { epoch, .. } => {
                write!(
                    f,
                    "its server holds map epoch {epoch}, newer than this one's"
                )
            }
            NotStored::NotCandidate => f.write_str("the disk is no place for it"),
            NotStored::Full => f.write_str("the disk is full"),
            NotStored::Busy(why) => write!(f, "busy: {why}"),
            NotStored::Conflict { blake3 } => {
                let held = azlin_proto::hex(blake3);
                write!(f, "the disk holds other bytes for it ({held})")
            }
            NotStored::Refused { status, why } => write!(f, "refused with {status}: {why}"),
            NotStored::OwnDisk(why) => write!(f, "this server's disk did not take it: {why}"),
            NotStored::OutOfReach(why) => f.write_str(why),
        }
    }
}

impl fmt::Display for NotKnown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not known whether it is stored: ")?;
        match self {
            NotKnown::NoAnswer(why) => write!(f, "no answer in time ({why})"),
            NotKnown::BrokeOff(why) => write!(f, "the connection broke off ({why})"),
            NotKnown::Unreadable(why) => write!(f, "the answer cannot be read ({why})"),
            NotKnown::Failed { status, why } => {
                write!(f, "the server failed with {status} ({why})")
            }
        }
    }
}

#[cfg(test)]
#[path = "wrote_tests.rs"]
mod tests;
