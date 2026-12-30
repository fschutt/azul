//! The session of a device: how it gets a new credential before the old one ends, and why no lost
//! message, full disk or second program can lock its owner out.
//!
//! A credential lives for some hours. The device asks for the next one with `session_refresh`, and
//! proves with its key that it is the one. The key is all that it needs: there is no other secret that
//! could be lost, stolen or spent. A new device asks in the same way as soon as it is let in.
//!
//! So whatever goes wrong, the device asks again, and at once:
//!
//! | what happens | what follows |
//! |---|---|
//! | the answer is lost, and a server may still be working on the question | the device asks again, and takes only the answer to its last question |
//! | a server is behind, or too busy | the next server is asked, with a new signature for its connection |
//! | two programs of one computer want one at the same time | one asks, and the other one takes what it got |
//! | the disk is full, or the record is damaged | this run of the program goes on; the next one asks once more |
//!
//! Each question names the credential that the device got last. That stops nobody, it only makes a copy
//! of the key visible: somebody who has copied it asks too, and from then on the two name different ones.
//! The person sees in the list of the devices on which day that was: [`OwnDevice::twice_on`]. So that one
//! device alone never looks like that, one program asks at a time ([`Keep::alone`]), and only the answer to
//! the last question counts ([`Turn::answered`]).
//!
//! Each question also says how often the device has asked since that credential. When a slow server gets to a
//! question that the device has given up long ago, the servers see from the number that it is an old one, and
//! it changes nothing. A program that has just started does not know the number any more. It begins at 1, and
//! the servers tell it where they are: [`Answered::AskAgain`].
//!
//! | module | what it has |
//! |---|---|
//! | [`who`] | who asks, and the proof with his key: [`Me`] |
//! | [`outside`] | the same proofs with a key that the program cannot read, as in a browser |
//! | [`session`] | [`Session`]: the credential that counts now; [`Turn`]: the questions for the next one |
//! | [`answer`] | what an answer means for the program: [`Answered`], [`Refused`] |
//! | [`issuers`] | which keys may give out a credential: [`Issuers`] |
//! | [`keep`] | the place where the program keeps it: [`Keep`] |
//! | [`mod@reach`] | whether a server has read far enough for this device: [`Reach`] |
//!
//! The crate opens no connection and no file, and reads no clock. It never deletes anything because a
//! server says so: a server that lies could empty every device otherwise. And it takes a credential only with
//! the signature of the storage: a made up one from the year 2100 would make each good one an older one.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented,
        clippy::indexing_slicing
    )
)]
#![warn(missing_docs)]

pub mod answer;
pub mod issuers;
pub mod keep;
pub mod outside;
pub mod reach;
pub mod session;
pub mod who;

mod record;

#[cfg(test)]
mod testkit_test;

pub use answer::{Answered, Closed, Ended, NotTaken, Refused, Said, Saved};
pub use azlin_creds::{AccountNotice, OwnDevice};
pub use issuers::{Issuers, NotGivenOut};
pub use keep::{Keep, KeepFault, NotAlone, Stored};
pub use outside::{HelloToSign, QuestionToSign};
pub use reach::{further, reach, Reach};
pub use session::{LocalTime, NotNow, Question, QuestionNumber, Session, Show, Turn};
pub use who::{Chip, Me, NoSignature, NotSigned, Signs, Who};
