//! How much an account may hold.
//!
//! On an encrypted drive nobody but the devices knows which file is which, so a file is deleted by an entry in
//! the log and a new head. Both are objects and need room. An account that is full could therefore never delete
//! anything. So entries and heads get a little more than the plan has, and files do not:
//!
//! ```text
//!                                        files      entries of the log, heads
//!  an account that writes                the plan   the plan, and a little more
//!  one that is unpaid, or held           nothing    what it held when that began, and a little more
//!   by the operator
//! ```
//!
//! The little more ([`more_than`]) is 64 MiB, or 1/4096 of the bytes when that is more. The index of the packs has
//! about 1/32,000 of the bytes, so with 64 MiB alone somebody with 20 TB could not tidy up when he is full. It is
//! counted for the account, and not again for each of its devices.
//!
//! The node asks here before a body comes, so that nobody sends 60 MiB for nothing. The leader of the metadata
//! group asks here again ([`of_entry`]), with its own rows, before it logs an entry. Only that decides.

use azlin_proto::control::{ControlSnapshot, INDEX_ALLOWANCE, INDEX_OBJECT_MAX};
use azlin_proto::raft::{QuotaCheck, RaftRequest, StoredBytes};
use azlin_proto::units::ByteSize;

use super::account::Writes;
use super::mark::{Holds, Mark};
use super::names::{self, Bucket};

/// The bytes of an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Used {
    /// What its devices stored.
    pub own: u64,
    /// What counts against its plan besides that: what guests left behind, and deleted versions as far as they are
    /// more than the plan.
    pub beside: u64,
}

impl Used {
    #[must_use]
    pub const fn all(self) -> u64 {
        self.own.saturating_add(self.beside)
    }
}

/// How much room a write has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Room {
    /// A file: what the plan has.
    Plan { plan: ByteSize },
    /// An entry or a head of an account that writes.
    PlanAndMore { plan: ByteSize },
    /// An entry or a head of an account that takes no files. `held` is what it had when that began. The plan is
    /// only shown: an account can be over it, for example after it went to a smaller one.
    HeldAndMore { held: ByteSize, plan: ByteSize },
}

/// How far entries and heads may go beyond `bytes`.
#[must_use]
pub const fn more_than(bytes: ByteSize) -> u64 {
    let part = bytes.get() / 4096;
    if part > INDEX_ALLOWANCE {
        part
    } else {
        INDEX_ALLOWANCE
    }
}

impl Room {
    /// The most bytes that the devices of the account may have stored after the write, while `beside` counts
    /// against its plan too ([`Used::beside`]).
    #[must_use]
    pub const fn line(self, beside: u64) -> u64 {
        match self {
            Room::Plan { plan } => plan.get().saturating_sub(beside),
            // it has no plan at all, so it has nothing that it could delete
            Room::PlanAndMore { plan } if plan.get() == 0 => 0,
            Room::PlanAndMore { plan } => {
                let left = plan.get().saturating_sub(beside);
                left.saturating_add(more_than(plan))
            }
            // what it held was written down without what counts besides. Somebody who went from 20 TB to a small plan
            // still has the index of 20 TB, so the part is one of what he held
            Room::HeldAndMore { held, .. } => held.get().saturating_add(more_than(held)),
        }
    }

    /// Whether `bytes` more fit.
    #[must_use]
    pub const fn takes(self, used: Used, bytes: ByteSize) -> bool {
        used.own.saturating_add(bytes.get()) <= self.line(used.beside)
    }

    /// The line that the node writes into an entry. The leader puts its own in its place.
    #[must_use]
    pub const fn proposed(self) -> QuotaCheck {
        QuotaCheck::Enforce(StoredBytes(self.line(0)))
    }

    /// The number that a client shows when there is no room. It is what somebody pays for, without the little
    /// more.
    #[must_use]
    pub const fn plan(self) -> ByteSize {
        match self {
            Room::Plan { plan } | Room::PlanAndMore { plan } | Room::HeldAndMore { plan, .. } => {
                plan
            }
        }
    }
}

/// What the leader sees of an entry that could be one of the log or a head.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seen {
    /// Its key says that it is one.
    Named,
    /// Room for a body that has no name yet. The node says up to which line, and it could say anything. What it
    /// wins with that is a reservation: when the body gets its name, its key decides.
    Unnamed { proposed: u64 },
}

/// The line of an entry of the metadata group, for an account of this protocol that writes an entry of its log or
/// a head. `None`: it is something else, and has the ordinary line.
///
/// `beside` is [`Used::beside`], and `held` is what a read-only account had when it became that, as long as its
/// state lets it write entries.
#[must_use]
pub fn of_entry(
    entry: &RaftRequest,
    rows: &ControlSnapshot,
    beside: u64,
    held: Option<ByteSize>,
) -> Option<StoredBytes> {
    let (bucket, seen) = look(entry)?;
    let row = rows.bucket(bucket)?;
    let plan = row.quota_bytes;
    let room = match (row.read_only, held) {
        (false, _) => Room::PlanAndMore { plan },
        (true, Some(held)) => Room::HeldAndMore { held, plan },
        // it takes no entries now, or nobody has written down yet where the little more begins
        (true, None) => return None,
    };
    let line = room.line(beside);
    match (seen, room) {
        (Seen::Named, _) => Some(StoredBytes(line)),
        // it asks for no more than the plan, so it is a file
        (Seen::Unnamed { proposed }, Room::Plan { plan } | Room::PlanAndMore { plan })
            if proposed <= plan.get() =>
        {
            None
        }
        (Seen::Unnamed { proposed }, _) => Some(StoredBytes(proposed.min(line))),
    }
}

fn look(entry: &RaftRequest) -> Option<(&str, Seen)> {
    match entry {
        RaftRequest::Asked { inner, .. } | RaftRequest::PutIfAbsent { inner } => look(inner),
        RaftRequest::Commit {
            bucket, key, meta, ..
        }
        | RaftRequest::Put {
            bucket, key, meta, ..
        } => match written(bucket, key, &meta.etag)? {
            Writes::Index if meta.size.get() <= INDEX_OBJECT_MAX => {
                Some((bucket.as_str(), Seen::Named))
            }
            Writes::Index | Writes::Files => None,
        },
        RaftRequest::SessionOpen {
            bucket,
            reserved,
            quota: QuotaCheck::Enforce(StoredBytes(proposed)),
            ..
        } if *reserved <= INDEX_OBJECT_MAX && Bucket::parse(bucket).is_some() => Some((
            bucket.as_str(),
            Seen::Unnamed {
                proposed: *proposed,
            },
        )),
        // What a guest writes (`Charged`) stays under the limit that he was given. Everything else has no key of
        // this protocol.
        _ => None,
    }
}

/// What an object is by its place and its mark. `None`: it has no place of this protocol.
fn written(bucket: &str, key: &str, mark: &str) -> Option<Writes> {
    let name = names::what_lies_at(bucket, key)?;
    Some(match Mark::parse(mark) {
        Some(Mark {
            holds: Holds::Records,
            ..
        }) => Writes::Index,
        Some(Mark {
            holds: Holds::Files,
            ..
        })
        | None => Writes::of(name.class()),
    })
}

#[cfg(test)]
#[path = "room_test.rs"]
mod tests;
