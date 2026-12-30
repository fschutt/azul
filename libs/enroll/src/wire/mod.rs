//! What a device and a node say to each other when an account gets a new device, and when a device is taken
//! out (planning/architecture.md section 7.4 and section 7.5).
//!
//! Example: Anna has a phone in her account and buys a laptop. The laptop shows its public keys as a row of
//! squares ([`JoinCode`]), the phone films them, both show the same six words, and Anna says yes on the phone.
//! The laptop says nothing to a server before that, because a server that listens to strangers can be filled up by
//! them.
//!
//! - [`squares`]: a long row of bytes as short lines, one line for each square, and back.
//! - [`join_code`]: what stands in the squares of a new device.
//!
//! The rules are not here. Who may let a device in and how long that waits is in the files beside this folder and
//! in `azlin_teamlog`.

pub mod join_code;
pub mod squares;

pub use join_code::{JoinCode, NoJoinCode};
pub use squares::{cut, NoSquare, Reader, Taken, TooLong, What, MOST_BYTES, MOST_SQUARES, PART};
