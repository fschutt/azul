//! The six words that a new computer and the one that lets it in both show.

use azlin_enroll::{join_code::JoinCode, phrase_of};

/// The six words of a code, with a space between each two.
#[must_use]
pub fn words(code: &JoinCode) -> String {
    phrase_of(code).to_string()
}
