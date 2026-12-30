//! File requests: a place in a space where somebody can put files without reading any (planning/
//! architecture.md section 5.12, "Requests").
//!
//! Example: a landlord makes the request "Meters" in his space and sends the address to forty tenants.
//! Each of them puts a picture into it. None of them sees the other pictures, and none has an account.
//!
//! Three programs work with it, and each has its part here:
//!
//! | who | what | module |
//! |---|---|---|
//! | the sender | cuts a file into pieces and seals each one to the key of the request | [`sealed`], [`pieces`] |
//! | the servers | take a piece or refuse it, and count | [`receive`] |
//! | a device of the space | checks all of it again, opens it and puts the file into a folder | [`adopt`], [`sealed`], [`pieces`] |
//!
//! The request itself is an order of the member list, signed by a manager ([`azlin_spaces::FileRequest`]).
//! So nothing here makes one, and a server cannot make one or change its limits.
//!
//! No files, no network, no clock: the time and the random bytes come from the caller.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod adopt;
pub mod count;
pub mod pieces;
pub mod receive;
pub mod sealed;

pub use adopt::{adopt, Adopted, Listed, Noted, WhyByHand};
pub use count::{Counted, Full};
pub use pieces::{Broken, Joining, Sending};
pub use receive::{receive, Coming, DropRow, Received, Refused};
pub use sealed::{open, seal, End, Folder, Head, Mail, Opened, SealError, SentName, What, PIECE_MOST};

/// What the check of the sender's signature said. It is made with the key that the request names, and
/// over the request, the drop, the length and the hash.
///
/// Caller: the check that is handed to [`receive`] and [`adopt`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signed {
    /// By the one who may send.
    Right,
    /// The file has no signature.
    Missing,
    /// It has one, and it is not his.
    Wrong,
}

#[cfg(test)]
mod testkit;
