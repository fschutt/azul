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
/// [`HEADER_STATE`]'s value for a token past its life.
pub const STATE_EXPIRED: &str = "expired";
/// [`HEADER_STATE`]'s value for a missing or wrong token.
pub const STATE_REFUSED: &str = "refused";

/// Why a node refused the admin token it was given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The token's life is over: azctl renews it through the token master.
    Expired,
    /// The token is wrong or missing (a rotation that was interrupted may have left the pending
    /// one valid).
    Wrong,
}

impl Refusal {
    /// The [`HEADER_STATE`] value a node answers a 401 with for this refusal: the one word the
    /// node writes and [`refusal`] reads back (the node wrote its own literals beside the
    /// constants, so a change of either turned every "expired" into "wrong token" at azctl, which
    /// then stopped renewing through the token master: X-DELTA-NODE-DATA-21).
    #[must_use]
    pub const fn state(self) -> &'static str {
        match self {
            Refusal::Expired => STATE_EXPIRED,
            Refusal::Wrong => STATE_REFUSED,
        }
    }
}

/// What a node's admin answer says of the token it was sent: its status and its [`HEADER_STATE`]
/// read together, in this one place (REVIEW28 X-AR3-NA4: three sites of azctl each read the 401).
/// None: the node did not refuse the token.
#[must_use]
pub fn refusal(status: u16, state: Option<&str>) -> Option<Refusal> {
    match (status, state) {
        (401, Some(STATE_EXPIRED)) => Some(Refusal::Expired),
        (401, _) => Some(Refusal::Wrong),
        _ => None,
    }
}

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
    fn x_ar3_na4_an_answer_refuses_the_token_only_with_a_401_and_says_why() {
        assert_eq!(refusal(401, Some("expired")), Some(Refusal::Expired));
        assert_eq!(refusal(401, Some("refused")), Some(Refusal::Wrong));
        assert_eq!(refusal(401, None), Some(Refusal::Wrong));
        assert_eq!(
            refusal(401, Some("Expired")),
            Some(Refusal::Wrong),
            "the word is exact"
        );
        for status in [200, 204, 400, 403, 404, 429, 500, 503] {
            assert_eq!(refusal(status, Some("expired")), None, "{status}");
            assert_eq!(refusal(status, None), None, "{status}");
        }
        assert_eq!(STATE_EXPIRED, "expired");
        assert_eq!(STATE_REFUSED, "refused");
    }

    /// X-DELTA-NODE-DATA-21: the word a node writes for a refusal is the word `refusal` reads back,
    /// for each kind of refusal - from the one `Refusal::state`, not from two literals.
    #[test]
    fn x_delta_node_data_21_a_refusals_word_reads_back_as_the_same_refusal() {
        for r in [Refusal::Expired, Refusal::Wrong] {
            assert_eq!(refusal(401, Some(r.state())), Some(r), "{r:?}");
        }
        assert_eq!(Refusal::Expired.state(), STATE_EXPIRED);
        assert_eq!(Refusal::Wrong.state(), STATE_REFUSED);
        assert_ne!(Refusal::Expired.state(), Refusal::Wrong.state());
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
