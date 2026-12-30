//! What the servers do with a file that comes in.
//!
//! The question is asked twice. The first time before the bytes are read, so that nobody sends a gigabyte
//! to a request that has ended. The second time in the step of the metadata group that writes the row:
//! two senders at the same moment both see 99 files, and only one of them is the hundredth.

use azlin_regbase::{DropId, LeaderTime, Sent, SignatureSet};
use azlin_seams::ByteCount;
use azlin_spaces::RequestRow;

use crate::{
    count::{Counted, Counts, Full, Piece},
    signed::{signed_by, Signed},
};

/// A piece on its way in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Coming {
    /// Its request, its id, its length and its hash.
    pub sent: Sent,
    /// The first piece of the same file, for a later one. The servers count files with it and believe it: who
    /// lies here puts more files into a request, and not more bytes. What belongs together says the sealed
    /// head.
    pub first: Option<DropId>,
}

impl Coming {
    fn piece(&self) -> Piece {
        match self.first {
            None => Piece::First,
            Some(_) => Piece::Later,
        }
    }
}

/// A piece that came in, as the registry keeps it. The row stays when the bytes are gone, or a sender who
/// never got his answer would send the same file a second time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DropRow {
    /// What came.
    pub what: Coming,
    /// When.
    pub at: LeaderTime,
    /// Whether it still counts when a device has taken it out.
    pub counts: Counts,
}

impl DropRow {
    /// The numbers of its request when a device took it out. Whoever deletes the bytes writes them in the same
    /// step.
    #[must_use]
    pub fn taken_out(&self, counted: Counted) -> Counted {
        let length = ByteCount::new(self.what.sent.length);
        counted.without(self.what.piece(), length, self.counts)
    }
}

/// What became of a piece.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Received {
    /// It comes in. Both values are written in one step.
    Now {
        /// The new row.
        row: DropRow,
        /// The new numbers of the request.
        counted: Counted,
    },
    /// The same piece came before, for example because the answer was lost. Nobody counts it again.
    Already {
        /// The row of the first time.
        row: DropRow,
    },
    /// It stays outside.
    Refused(Refused),
}

/// Why a piece stays outside.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// There is no such request.
    NoRequest,
    /// Another piece has this id. The sender draws a new one.
    IdTaken,
    /// The request was ended, or its time has passed.
    Over,
    /// It is a later piece, and the first one of its file is not here.
    NoFirst,
    /// The request takes files from one sender only, and this one is not signed by him.
    NotFromTheSender,
    /// The request holds as much as it may.
    Full(Full),
}

/// What the registry knows about a piece that comes.
#[derive(Clone, Copy, Debug)]
pub struct Known<'a> {
    /// The request, as the member list has it.
    pub request: Option<&'a RequestRow>,
    /// What it has received.
    pub counted: Counted,
    /// The row with the id of this piece in this request.
    pub same_id: Option<&'a DropRow>,
    /// The row with the id of the first piece, when this is a later one.
    pub first: Option<&'a DropRow>,
}

/// Whether the servers take a piece. The same function on the leader before the bytes are read, and in the
/// step that writes the row.
///
/// `signatures` are the ones of the sender. They count only when the request names a sender.
#[must_use]
pub fn receive(
    known: Known<'_>,
    coming: Coming,
    signatures: Option<&SignatureSet>,
    now: LeaderTime,
) -> Received {
    let Some(row) = known.request else {
        return Received::Refused(Refused::NoRequest);
    };
    // The answer of the first time holds for the second time too, even when the request has ended since.
    if let Some(before) = known.same_id {
        return if before.what == coming {
            Received::Already { row: *before }
        } else {
            Received::Refused(Refused::IdTaken)
        };
    }
    if is_over(row, now) {
        return Received::Refused(Refused::Over);
    }
    let counts = match &row.request.writer {
        None => Counts::ForGood,
        Some(writer) => match signed_by(writer, &coming.sent, signatures) {
            Signed::Right => Counts::WhileItLies,
            Signed::Missing | Signed::Wrong => {
                return Received::Refused(Refused::NotFromTheSender);
            }
        },
    };
    match (coming.first, known.first) {
        (None, _) => {}
        // the row that is named has to be a first one, in the same request
        (Some(first), Some(there))
            if there.what.sent.drop == first
                && there.what.sent.request == coming.sent.request
                && there.what.first.is_none() => {}
        (Some(_), _) => return Received::Refused(Refused::NoFirst),
    }
    let length = ByteCount::new(coming.sent.length);
    match known.counted.with(coming.piece(), length, &row.request) {
        Ok(counted) => Received::Now {
            row: DropRow {
                what: coming,
                at: now,
                counts,
            },
            counted,
        },
        Err(full) => Received::Refused(Refused::Full(full)),
    }
}

/// Whether a request takes files no more. `expires` is the first moment at which it does not.
#[must_use]
pub fn is_over(row: &RequestRow, now: LeaderTime) -> bool {
    row.ended_at.is_some() || row.request.expires.is_some_and(|end| now >= end)
}

#[cfg(test)]
#[path = "receive_test.rs"]
mod tests;
