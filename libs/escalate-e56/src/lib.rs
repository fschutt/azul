//! What reaches us before anybody has signed in, and what a stranger writes for others to read
//! (planning/architecture.md section 12 E5 and E6; build unit S47).
//!
//! *Example.* Everybody who has the address of a link can try passwords at it, and everybody who has the address of
//! a request can send files into it. Neither has an account, so there is nobody to blame and nobody to shut out. The
//! limits have to hold by themselves. And the name of the file that he sends is his: it may say `invoice.pdf` and be
//! a program.
//!
//! | module | what is in it |
//! |---|---|
//! | [`damage`] | what a stranger makes of good bytes: cut, changed, with lengths that are not true |
//! | [`texts`] | names and texts that say something else than they show, and the rule that finds those |
//!
//! The tests: `before_sign_in.rs` guesses passwords for a day and fills a request, `hostile_bytes.rs` holds damaged
//! links, codes, records and sealed files against their readers, `hostile_text.rs` looks at what a person sees.
//!
//! Each library tests its own readers beside them. Here stands what goes through several of them, and one rule for
//! all. How a new device comes in, and who can stop it, is tested in `libs/escalate-e2`.
//!
//! It is a library for tests and nobody ships it. It reads no clock and no file, and all its random bytes come from a
//! number, so each run is the same.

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

pub mod damage;
pub mod texts;

pub use azlin_escalate_e2::people::Dice;
pub use azlin_escalate_e2::{check, Fault};

use azul_crypto::Rng;

/// So many random bytes.
pub fn bytes_of<const N: usize>(dice: &mut Dice) -> Result<[u8; N], Fault> {
    let mut out = [0; N];
    dice.fill(&mut out).map_err(Fault::at("random bytes"))?;
    Ok(out)
}

/// A number from 0 on and below `end`, which is at least 1.
pub fn below(dice: &mut Dice, end: u64) -> Result<u64, Fault> {
    let number = u64::from_be_bytes(bytes_of(dice)?);
    number
        .checked_rem(end)
        .ok_or_else(|| Fault::new("there is no number below 0"))
}
