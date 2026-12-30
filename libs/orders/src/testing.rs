//! For the tests of this crate and of a program that is built on it (feature `testing`).

use azul_crypto::{
    registry::SUITE_STRONG_1024,
    rng::OsRng,
    sig::{sig_keygen, SigningKeys},
};

#[cfg(unix)]
mod machine;

#[cfg(unix)]
pub use machine::{claim_with, content, line, read, unreadable, Bed, Fake, Owned, PROGRAM};

/// Names that a shell would take for a command, an option or the end of a line.
pub static HOSTILE: &[&str] = &["$(reboot)", "`id`", "a'b\"c", "two\nlines", "-rf", "; rm x", "../../etc/passwd", "", "\u{0}"];

/// # Panics
///
/// The computer gives no random numbers.
#[must_use]
pub fn keys() -> SigningKeys {
    sig_keygen(SUITE_STRONG_1024, &mut OsRng).unwrap().1
}
