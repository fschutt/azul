//! A node's signed statement of what a bucket holds: HeadBucket sends it in
//! [`USAGE_PROOF_HEADER`] and an app hands it to the token server when it moves its drive to a
//! smaller tier, so the token server decides whether the data fits on the node's count and not
//! on the app's word. The control database keeps no bucket's usage in the clear (`quota_usage`
//! names no bucket; `bucket_frozen` holds a read-only bucket's bytes sealed to its block); the
//! token server sees one bucket's figure only when its owner asks for the move.

use crate::keys::{ed, HasStoreKeys};
use crate::rowsig::Msg;

/// HeadBucket's header with the node's [`UsageProof`] (`<node id>.<at>.<held>.<signature>`),
/// as the contract names it.
pub use azlin_contract::USAGE_PROOF_HEADER;

/// How old a statement the token server still takes: a few minutes for the app's round trip,
/// not long enough for a drive to be emptied, proven and filled again unseen.
pub const USAGE_PROOF_MAX_AGE_SECS: crate::units::Secs = crate::units::Secs::new(15 * 60);

/// What node `node_id` counted of `bucket` at `at`: `held` bytes, its objects' stored bytes and
/// the parts of its unfinished uploads, as the quota counts them; and `retained`, the bytes of
/// its deleted and overwritten versions it keeps (trash, versions), which the node's write gate
/// counts past the quota (OD28). A statement of a node from before them names none
/// (`<node id>.<at>.<held>.<signature>`); one that names them is
/// `<node id>.<at>.<held>.<retained>.<signature>`, signed over them too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageProof {
    pub node_id: i64,
    pub bucket: String,
    pub held: u64,
    pub retained: Option<u64>,
    pub at: i64,
}

impl UsageProof {
    /// What the node's write gate counts against `quota`: the held bytes and the retained ones
    /// past it (ARCH27 K1-3: a smaller tier taken on `held` alone refused every write after the
    /// move while trash and versions stayed over the new quota).
    #[must_use]
    pub fn counted_against(&self, quota: u64) -> u64 {
        self.held
            .saturating_add(self.retained.unwrap_or(0).saturating_sub(quota))
    }
}

/// A statement the token server does not take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UsageRefused {
    /// Not `<node id>.<at>.<held>.<signature>`.
    Unreadable,
    /// Older than [`USAGE_PROOF_MAX_AGE_SECS`], or from the future.
    Stale,
    /// Not signed by the node it names for this bucket and these bytes.
    Unsigned,
}

impl UsageProof {
    /// What the signature covers: the bucket, the bytes, the time and the node, typed.
    fn msg(&self) -> Vec<u8> {
        let int = |n: u64| i64::try_from(n).unwrap_or(i64::MAX);
        match self.retained {
            None => Msg::new("usage_proof")
                .int(self.node_id)
                .text(&self.bucket)
                .int(int(self.held))
                .int(self.at)
                .bytes(),
            Some(retained) => Msg::new("usage_proof_retained")
                .int(self.node_id)
                .text(&self.bucket)
                .int(int(self.held))
                .int(int(retained))
                .int(self.at)
                .bytes(),
        }
    }

    /// The header value, signed with the node's identity.
    #[must_use]
    pub fn header(&self, by: &impl HasStoreKeys) -> String {
        let sig = ed::sign_b64(&by.store_keys().identity(), &self.msg());
        match self.retained {
            None => format!("{}.{}.{}.{sig}", self.node_id, self.at, self.held),
            Some(r) => format!("{}.{}.{}.{r}.{sig}", self.node_id, self.at, self.held),
        }
    }

    /// The statement in `header` about `bucket`, checked against the signing key the control
    /// plane lists for the node it names (`sign_pubkey_of`) and against `now`.
    ///
    /// # Errors
    ///
    /// [`UsageRefused`]: unreadable, stale, or not the node's signature.
    pub fn verify(
        header: &str,
        bucket: &str,
        now: i64,
        sign_pubkey_of: impl Fn(i64) -> Option<String>,
    ) -> Result<UsageProof, UsageRefused> {
        // four parts from a node before `retained`, five after (a signature has no point)
        let parts: Vec<&str> = header.trim().split('.').collect();
        let (numbers, sig) = match parts.split_last() {
            Some((sig, numbers)) if !sig.is_empty() && matches!(numbers.len(), 3 | 4) => {
                (numbers, *sig)
            }
            _ => return Err(UsageRefused::Unreadable),
        };
        let number = |i: usize| numbers.get(i).and_then(|p| p.parse::<i64>().ok());
        let (Some(node_id), Some(at), Some(held)) = (number(0), number(1), number(2)) else {
            return Err(UsageRefused::Unreadable);
        };
        let held = u64::try_from(held).map_err(|_| UsageRefused::Unreadable)?;
        let retained = match numbers.get(3) {
            None => None,
            Some(r) => Some(r.parse::<u64>().map_err(|_| UsageRefused::Unreadable)?),
        };
        // `at` is the header's number: saturating, so the extremes are stale, not an overflow
        // (REVIEW28 P2-12: i64::MIN panicked a debug build and wrapped a release one)
        if at > now.saturating_add(60) || now.saturating_sub(at) > USAGE_PROOF_MAX_AGE_SECS.to_i64()
        {
            return Err(UsageRefused::Stale);
        }
        let proof = UsageProof {
            node_id,
            bucket: bucket.to_string(),
            held,
            retained,
            at,
        };
        let key = sign_pubkey_of(node_id).ok_or(UsageRefused::Unsigned)?;
        ed::verify_b64(&key, &proof.msg(), sig).map_err(|_| UsageRefused::Unsigned)?;
        Ok(proof)
    }
}
