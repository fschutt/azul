//! The node admin token's lifetime and renewal (ENTERPRISE27 B01, OD6), shared by the node (`s3d`)
//! and the operator tool (`azctl`).
//!
//! - A token lives [`LIFETIME_SECS`] from when the node took its hash (node.toml
//!   `admin_token_set_at`). The node then refuses it with 401 and [`HEADER_STATE`] `expired`.
//! - Every answer to an accepted token carries [`HEADER_SET_AT`] and [`HEADER_EXPIRES_AT`]. Once a
//!   third of the life has passed ([`renewal_due`]) azctl rotates the token on its own, through
//!   `POST /admin/admin-token` and the current token, as `secrets rotate node-admin` does.
//! - A token that expired anyway (a node nobody looked at for months) is renewed with a
//!   [`Renewal`]: the new hash, the node and the time, signed by a token-master generation the node
//!   trusts. The master signs the rows the node acts on already, so this grants it nothing new; a
//!   leaked old token alone renews nothing.

use serde::{Deserialize, Serialize};

/// How long an admin token is taken: 90 days.
pub const LIFETIME_SECS: crate::units::Secs = crate::units::Secs::new(90 * 86_400);

/// The shortest lifetime a dev build's node.toml `[dev] admin_token_lifetime_secs` may set (the
/// chaos scenario's expired token).
pub const MIN_LIFETIME_SECS: crate::units::Secs = crate::units::Secs::new(10);

/// How far a renewal's time may be from the node's clock.
pub const RENEWAL_SKEW_SECS: crate::units::Secs = crate::units::Secs::new(600);

/// The answer header with the token's start (unix seconds).
pub const HEADER_SET_AT: &str = "azlin-admin-token-set-at";
/// The answer header with the token's end (unix seconds).
pub const HEADER_EXPIRES_AT: &str = "azlin-admin-token-expires-at";
/// The 401's header saying why: `expired`, or `refused` for a missing or wrong token.
pub const HEADER_STATE: &str = "azlin-admin-token";

/// Whether azctl should rotate a token that started at `set_at` and ends at `expires_at`: a third
/// of its life has passed (30 of 90 days), so a node an operator looks at monthly never sees one
/// expire.
pub fn renewal_due(set_at: i64, expires_at: i64, now: i64) -> bool {
    let life = expires_at.saturating_sub(set_at).max(0);
    now >= set_at.saturating_add(life / 3)
}

/// A master-signed renewal of an expired (or lost) admin token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Renewal {
    /// When azctl signed it (unix seconds).
    pub at: i64,
    /// The token-master signature of [`renewal_message`] (base64).
    pub sig: String,
}

/// What a [`Renewal`] signs: the node, the new token's hash and the time, under its own domain.
pub fn renewal_message(node_id: u64, sha256: &str, at: i64) -> Vec<u8> {
    let mut m = b"azlin-admin-token-renewal-v1".to_vec();
    for part in [
        node_id.to_string(),
        sha256.to_ascii_lowercase(),
        at.to_string(),
    ] {
        m.push(0);
        m.extend_from_slice(part.as_bytes());
    }
    m
}

/// Whether a renewal signed at `at` is recent enough at `now`.
pub fn renewal_fresh(at: i64, now: i64) -> bool {
    // the distance, never `abs()` of a difference: `i64::MIN.abs()` panics, or wraps to a
    // negative number that read as fresh (ARCH27 K8 PATTERN)
    at.abs_diff(now) <= RENEWAL_SKEW_SECS.to_i64().unsigned_abs()
}

/// The parsed set-at and expires-at headers of an answer.
pub fn lifetime_of(set_at: Option<&str>, expires_at: Option<&str>) -> Option<(i64, i64)> {
    let set = set_at?.trim().parse().ok()?;
    let end = expires_at?.trim().parse().ok()?;
    Some((set, end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_is_renewed_after_a_third_of_its_life() {
        let set = 1_000_000;
        let end = set + LIFETIME_SECS.to_i64();
        assert!(!renewal_due(set, end, set));
        assert!(!renewal_due(set, end, set + 29 * 86_400));
        assert!(renewal_due(set, end, set + 30 * 86_400));
        assert!(renewal_due(set, end, end + 1));
        // a dev node's minute-long token: after 20 s
        assert!(!renewal_due(0, 60, 19));
        assert!(renewal_due(0, 60, 20));
    }

    #[test]
    fn a_renewal_signs_the_node_the_hash_and_the_time_under_its_own_domain() {
        let a = renewal_message(3, &"AB".repeat(32), 100);
        assert!(a.starts_with(b"azlin-admin-token-renewal-v1"));
        assert_eq!(a, renewal_message(3, &"ab".repeat(32), 100), "hex case");
        assert_ne!(a, renewal_message(4, &"ab".repeat(32), 100));
        assert_ne!(a, renewal_message(3, &"cd".repeat(32), 100));
        assert_ne!(a, renewal_message(3, &"ab".repeat(32), 101));
        assert!(!a.starts_with(b"azlin-row-v1"));
        assert!(renewal_fresh(100, 100 + RENEWAL_SKEW_SECS.to_i64()));
        assert!(!renewal_fresh(100, 101 + RENEWAL_SKEW_SECS.to_i64()));
        assert!(!renewal_fresh(101 + RENEWAL_SKEW_SECS.to_i64(), 100));
        // K8 PATTERN: a signing time at the end of the range is no renewal, not a wrapped one
        assert!(!renewal_fresh(i64::MIN, 1_790_000_000));
        assert!(!renewal_fresh(i64::MAX, 1_790_000_000));
        assert!(!renewal_fresh(1_790_000_000, i64::MIN));
        assert_eq!(lifetime_of(Some("5"), Some(" 9")), Some((5, 9)));
        assert_eq!(lifetime_of(Some("5"), None), None);
        assert_eq!(lifetime_of(Some("x"), Some("9")), None);
    }
}
