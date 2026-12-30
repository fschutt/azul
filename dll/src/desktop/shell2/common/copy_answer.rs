//! What an app hears of a copy it asked for: from the outcome of a transport ([`Published`]) to the answer of the public
//! API ([`CopyAnswer`]).

use azul_core::{
    clipboard::{CopyAnswer, CopyRefusal},
    task::Instant,
};
use azul_layout::managers::clipboard::AppCopy;

use super::clipboard::Published;

/// How long a system that answers late has for it, in milliseconds. A Wayland compositor and iOS answer within a frame or two.
/// After this the app hears "not known", so that it does not wait for ever with what it wants to say.
pub const LATE_ANSWER_MS: u64 = 1_000;

/// The copy as its window remembers it, right after it was made at `now`. `refusal` is the reason if it was refused.
#[must_use]
pub fn at_once(published: Published, refusal: CopyRefusal, now: Instant) -> AppCopy {
    match published {
        Published::Done => AppCopy::Answered(CopyAnswer::Accepted),
        Published::Unmarked => AppCopy::Answered(CopyAnswer::AcceptedUnmarked),
        Published::NotKnown => AppCopy::Answered(CopyAnswer::NotKnown),
        Published::NotYet(receipt) => AppCopy::Waits {
            receipt,
            since: now,
        },
        Published::Refused => AppCopy::Answered(CopyAnswer::Refused(refusal)),
    }
}

/// The answer to a copy that has waited for `waited_ms`, when the system says `now` about it. `None`: it goes on waiting.
#[must_use]
pub fn later(now: Published, waited_ms: u64) -> Option<CopyAnswer> {
    match now {
        Published::Done => Some(CopyAnswer::Accepted),
        Published::Unmarked => Some(CopyAnswer::AcceptedUnmarked),
        Published::NotKnown => Some(CopyAnswer::NotKnown),
        Published::NotYet(_) => (waited_ms >= LATE_ANSWER_MS).then_some(CopyAnswer::NotKnown),
        // It could be encoded, or there would be no receipt.
        Published::Refused => Some(CopyAnswer::Refused(CopyRefusal::System)),
    }
}

#[cfg(test)]
#[path = "copy_answer_test.rs"]
mod copy_answer_test;
