//! The registry's hard limits on a member's devices and on enrollments nobody approved
//! (planning/architecture.md section 5.10 `max_devices_per_member`, section 1.4 rule 4 "Everything
//! has a limit, stated up front"; build unit S9, lane W1-S9c).
//!
//! The user-facing rates of an enrollment (how many requests a person may open a day) are
//! `azlin-enroll`'s (COMMON-W1R R13, drift D-4b); this module keeps only the STRUCTURAL caps the
//! registry's rows need so that a member cannot have an unbounded number of device rows pending.

use azlin_keys::Span;

use crate::policy::PolicyCore;

/// The most devices of one member that may be pending at the same time (a begin that was not yet
/// approved counts, a revoked or an expired one does not). The hard cap only: `azlin-enroll`'s rate
/// limit is lower, and a glue test (ENROLL-WIRE) asserts this number is not below it.
///
/// Implements planning/architecture.md section 7.5 ("Rate limits per person") as the registry's
/// structural bound.
///
/// Caller: `enroll::begin` (the `too_many_pending` refusal).
pub const MAX_PENDING_PER_MEMBER: u8 = 3;

/// How long a begin that nobody approved stays: a `Pending` device without a `hold_until` whose
/// `last_seen` day is more than this many days back is expired by `sweep_holds` and counts for
/// nothing against the member's limits. Whole days (the begin's own time is a day start, D37).
///
/// Implements planning/architecture.md section 1.4 rule 4 (a state that is entered by anybody
/// before any credential has a lifetime).
///
/// Caller: `hold::is_stale_begin`, therefore `enroll::begin` and `hold::sweep_holds`.
pub const PENDING_BEGIN_TTL: Span = Span::days(7);

/// The most devices of one member the registry ever allows, whatever the policy says: the old
/// token server's `DEVICES_MAX` (64). A policy value above it is clamped to it.
///
/// Implements planning/architecture.md section 5.10 (`max_devices_per_member` 10 by default) and
/// section 1.4 rule 4.
///
/// Caller: `devices_cap`.
pub const DEVICES_PER_MEMBER_HARD_MAX: u8 = 64;

/// How many accounts one pass of the sweep for expired begins reads at most (one page of devices
/// each). A stop-gap bound: the store has no work list for begins nobody approved (drift row
/// X-DELTA-W1S9C-4); with one the scan goes away.
///
/// Caller: `hold::sweep_holds`.
pub const SWEEP_SCAN_ACCOUNTS_MAX: usize = 100;

/// The most devices of a member the policy lets it have, live (active or pending): the policy's
/// `max_devices_per_member`, clamped to [`DEVICES_PER_MEMBER_HARD_MAX`].
///
/// Implements planning/architecture.md section 5.10 (`max_devices_per_member`).
///
/// Caller: `enroll::begin`.
pub fn devices_cap(policy: &PolicyCore) -> u8 {
    policy
        .max_devices_per_member
        .min(DEVICES_PER_MEMBER_HARD_MAX)
}
