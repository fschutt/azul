//! How many devices of one person there may be, and how long one may wait that nobody has let in.
//!
//! Whoever asks has the word of the company's sign-in, so nobody counts how often he asks on one day.

use azlin_keys::Span;
use azlin_policy::Policy;

/// So many devices of one person may wait at the same time. One that is out does not count, and one that nobody has let in for
/// longer than [`PENDING_BEGIN_TTL`] does not count either.
pub const MAX_PENDING_PER_MEMBER: u8 = 3;

/// So long a device may wait that nobody has let in. Whole days, because the row knows only the day on which it asked.
pub const PENDING_BEGIN_TTL: Span = Span::days(7);

/// No person has more devices than this, whatever the policy says.
pub const DEVICES_PER_MEMBER_HARD_MAX: u8 = 64;

/// So many devices a person may have by these rules, those that wait included.
pub fn devices_cap(rules: &Policy) -> u8 {
    rules
        .max_devices_per_member
        .min(DEVICES_PER_MEMBER_HARD_MAX)
}
