//! How long a credential lives (planning/architecture.md section 5.10 `credential_ttl_s` "12 h / 12 h /
//! 12 h / 1 h", section 2.4 "credentials last their lifetime (12 h, 1 h for business)"; build unit S9,
//! lane W1-S9b).

use azlin_keys::Span;

use crate::policy::PolicyCore;

/// The longest a credential lives, whatever the policy says (section 5.10: 12 h).
pub const MAX_CREDENTIAL_TTL: Span = Span::hours(12);

/// The shortest a credential lives, whatever the policy says: a refresh that granted a credential
/// that ends before it is used would be no refresh.
pub const MIN_CREDENTIAL_TTL: Span = Span::minutes(1);

/// The longest a credential lives while its account is banned and within its grace (the token
/// server's `CRED_SECS`): a link presigned with it dies within the hour.
pub const BANNED_CREDENTIAL_TTL: Span = Span::hours(1);

/// How long a credential of this policy lives: the policy's `credential_ttl`, at least
/// [`MIN_CREDENTIAL_TTL`] and at most [`MAX_CREDENTIAL_TTL`].
///
/// Implements planning/architecture.md section 5.10 (`credential_ttl_s`).
///
/// Caller: `apply_refresh`.
pub(crate) fn credential_ttl(policy: &PolicyCore) -> Span {
    policy
        .credential_ttl
        .clamp(MIN_CREDENTIAL_TTL, MAX_CREDENTIAL_TTL)
}
