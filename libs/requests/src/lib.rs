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
//! | the servers | take a piece or refuse it, and count | [`receive`](mod@receive) |
//! | a device of the space | checks all of it again, opens it and puts the file into a folder | [`adopt`](mod@adopt), [`sealed`], [`pieces`] |
//! | whoever makes a request, and a device that opens it | the key of the request, out of the key of the space | [`key`] |
//!
//! The request itself is an order of the member list, signed by a manager ([`azlin_spaces::FileRequest`]).
//! So nothing here makes one, and a server cannot make one or change its limits.
//!
//! No files, no network, no clock: the time and the random bytes come from the caller.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod adopt;
pub mod count;
pub mod key;
pub mod pieces;
pub mod receive;
pub mod sealed;
pub mod signed;

pub use adopt::{adopt, Adopted, Listed, Noted, WhyByHand};
pub use count::{Counted, Counts, Full, Piece, LATER_LEAST};
pub use key::{request_key, secret_for};
pub use pieces::{DoesNotFit, FileState, Joining, Sending};
pub use receive::{is_over, receive, Coming, DropRow, Known, Received, Refused};
pub use sealed::{
    check_beginning, open, seal, FileSecret, Folder, Head, Mail, Opened, Rest, SealError, SentName,
    What, PIECES_MOST, PIECE_MOST,
};
pub use signed::Signed;

#[cfg(test)]
mod testkit;
