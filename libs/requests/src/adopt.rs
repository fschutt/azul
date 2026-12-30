//! What a device of the space does with a file that lies in a request.
//!
//! The device believes no server here. The request stands in the member list, which it has checked, and it
//! checks the limits, the time and the signature of the sender again. A server that was taken over can
//! hide a file. It cannot slip one in under the name of the mail server.
//!
//! **A file that does not count is not thrown away.** It stays where it is, and a manager sees it with the
//! reason: "came after the end of the request". He takes it in by hand or deletes it.
//!
//! **A file counts once.** The deletion of a drop is a signed record in the log of the space. So a server
//! that brings back an old copy changes nothing: the record says that the file was seen to.

use azlin_content::PackName;
use azlin_regbase::{DropId, LeaderTime, RequestId, SignerPublic};
use azlin_seams::ByteCount;
use azlin_spaces::RequestRow;

use crate::{
    count::{Counted, Full, Piece},
    Signed,
};

/// One line of the list of what lies in the requests. A server wrote it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Listed {
    /// The request.
    pub request: RequestId,
    /// The piece.
    pub drop: DropId,
    /// The first piece of its file, for a later one.
    pub first: Option<DropId>,
    /// Its length.
    pub length: ByteCount,
    /// The hash of its bytes. The device compares it with what it gets.
    pub hash: PackName,
    /// When it came, as the servers say.
    pub at: LeaderTime,
}

/// What the signed records of the space say about a piece.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Noted {
    /// Nothing yet.
    No,
    /// A device took it in, or a person refused it.
    Done,
}

/// What a device does with a piece.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Adopted {
    /// It opens it and joins it with the others of its file. The numbers are the ones with this piece.
    TakeIn(Counted),
    /// It was seen to before, and an old copy came back. The device deletes it again and shows nobody
    /// anything.
    DeleteAgain,
    /// A manager decides.
    ByHand(WhyByHand),
}

/// Why a file is not taken in by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhyByHand {
    /// The member list has no such request. A server made it up, or this device has an old list.
    NoRequest,
    /// The request was ended. When the file came, only the servers say: so nothing comes in by itself any
    /// more, also not what is said to have come the day before.
    Ended,
    /// It came after the last day of the request.
    TooLate,
    /// The request takes files from one sender only, and the file has no signature.
    NotSigned,
    /// The signature is not his.
    SignedByAnother,
    /// The request holds more than it may. The servers should have refused it.
    Full(Full),
}

/// What a device does with a piece that the servers list.
///
/// `before` counts what this request had received before this piece, by the device's own count: the pieces
/// that the signed records name, and the ones that stand before this one in the list.
#[must_use]
pub fn adopt(
    request: Option<&RequestRow>,
    before: Counted,
    noted: Noted,
    listed: &Listed,
    signed: impl FnOnce(&SignerPublic) -> Signed,
) -> Adopted {
    match noted {
        Noted::Done => return Adopted::DeleteAgain,
        Noted::No => {}
    }
    let Some(row) = request.filter(|row| row.request.request == listed.request) else {
        return Adopted::ByHand(WhyByHand::NoRequest);
    };
    if row.ended_at.is_some() {
        return Adopted::ByHand(WhyByHand::Ended);
    }
    if row.request.expires.is_some_and(|end| listed.at >= end) {
        return Adopted::ByHand(WhyByHand::TooLate);
    }
    if let Some(writer) = &row.request.writer {
        match signed(writer) {
            Signed::Right => {}
            Signed::Missing => return Adopted::ByHand(WhyByHand::NotSigned),
            Signed::Wrong => return Adopted::ByHand(WhyByHand::SignedByAnother),
        }
    }
    let piece = match listed.first {
        None => Piece::First,
        Some(_) => Piece::Later,
    };
    match before.with(piece, listed.length, &row.request) {
        Ok(counted) => Adopted::TakeIn(counted),
        Err(full) => Adopted::ByHand(WhyByHand::Full(full)),
    }
}

#[cfg(test)]
#[path = "adopt_test.rs"]
mod tests;
