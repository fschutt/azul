//! A file request: a place in a space where somebody can put files without reading any (planning/
//! architecture.md section 5.12 "Requests").
//!
//! The request stands in the member list, signed by a manager with all its fields. So a server can neither
//! make one nor change a limit, and somebody who managed the space until Monday cannot make one on Friday
//! that "is of last week": in a list the order decides.

use core::num::NonZeroU32;

use azlin_regbase::{LeaderTime, RequestId, SealPublic, SignerPublic};
use azlin_seams::{ByteCount, Stamp};

use crate::state::Actor;

/// A file request with everything that it allows.
///
/// Example: "Inbox" takes at most 100 files and 1 GB until the end of January, and only the mail server of
/// the company may send. `writer` is then the key of that server.
///
/// Implements planning/architecture.md section 5.12 (Requests: `expires_at`, `max_files`, `max_bytes`).
///
/// Caller: `SpaceOp::RequestSet`, `SpaceState::request`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileRequest {
    /// Its id.
    pub request: RequestId,
    /// The files are sealed to this key. Only the devices of the space have the other half.
    pub key: SealPublic,
    /// The only one who may send something, by the key with which he signs his files. Without it everybody
    /// may who has the address.
    pub writer: Option<SignerPublic>,
    /// Until when it takes files. Without it there is no end but `request_end`.
    pub expires: Option<LeaderTime>,
    /// The most files.
    pub most_files: NonZeroU32,
    /// The most bytes of all files together; never 0.
    pub most_bytes: ByteCount,
}

impl FileRequest {
    /// The most files of a request for which nobody chose a number.
    pub const START_FILES: NonZeroU32 = match NonZeroU32::new(100) {
        Some(files) => files,
        None => NonZeroU32::MIN,
    };
    /// The most bytes of a request for which nobody chose a number.
    pub const START_SIZE: ByteCount = ByteCount::gib(1);
}

/// A file request as the member list has it now.
///
/// Implements planning/architecture.md section 5.12 (Requests).
///
/// Caller: `SpaceState::request`, `SpaceDelta::Request` (the registry glue writes the row).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequestRow {
    /// What it allows.
    pub request: FileRequest,
    /// The leader's stamp of the entry that made it. A change of the request leaves this one.
    pub made_at: Stamp,
    /// Whoever signed the entry that set it last, so he stands behind it. It can be a guest who manages the space.
    ///
    /// Example: Anna's phone is stolen, and the thief makes a request with it. Then she locks all her devices but
    /// one. A request that she set before that moment takes no files until a manager sets it again.
    pub by: Actor,
    /// The leader's stamp of that entry. The entry that ends the request leaves `by` and this one.
    pub set_at: Stamp,
    /// The leader's stamp of the entry that ended it; `None` while it is open. An ended request stays in the
    /// list, so its id is never given a second time.
    pub ended_at: Option<Stamp>,
}
