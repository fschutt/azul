//! The session of a device: how it gets a new credential before the old one ends, and why no lost
//! message, full disk or second program can lock its owner out.
//!
//! A credential lives for some hours. The device asks for the next one with `session_refresh`. Most
//! devices prove themselves with their key. Whoever has no key has a token instead, and the server
//! gives a new token with each credential. The old one is spent then.
//!
//! A token has a trap, and most of this crate is about it. The server gives a token up when somebody
//! shows it a second time after the next one was used, because that is what a thief would do. A
//! device that is not careful looks the same:
//!
//! | what happens | what the thief-alarm would see | what this crate does |
//! |---|---|---|
//! | the answer is lost, and the device asks again while the first question is still on its way | the old token twice | it waits until no server can be working on the first one ([`GONE`]) |
//! | two programs of one computer ask at the same time | the old token twice | one asks, the other one takes what it got ([`NotNow::Renewed`]) |
//! | the new token is used, and the program ends before it is written down | the old token after the new one | it is written down first |
//!
//! With a key none of this matters: each question is signed anew for its connection, so a device
//! with a key asks again at once.
//!
//! | module | what it has |
//! |---|---|
//! | [`who`] | who asks, and the proof with his key: [`Me`] |
//! | [`session`] | [`Session`]: the credential that counts now; [`Turn`] and [`Sent`]: a question for the next one |
//! | [`answer`] | what an answer means for the program: [`Answered`], [`Refused`] |
//! | [`keep`] | the place where the program keeps it: [`Keep`] |
//! | [`mod@reach`] | whether a server has read far enough for this device: [`Reach`] |
//!
//! The crate opens no connection and no file, and reads no clock. It never deletes anything because a
//! server says so: a server that lies could empty every device otherwise.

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
pub mod keep;
pub mod reach;
pub mod session;
pub mod who;

mod record;

#[cfg(test)]
mod testkit_test;

pub use answer::{Answered, Closed, Ended, NotTaken, Refused, Said, Saved};
pub use keep::{Keep, KeepFault, NotAlone, Stored};
pub use reach::{further, reach, Reach};
pub use session::{AskAgain, LocalTime, NoQuestion, NotNow, Sent, Session, Show, Turn, GONE};
pub use who::{Chip, Me, NoSignature, NotSigned, Signs, Who};
