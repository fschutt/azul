//! The payments key of a cluster of one's own.
//!
//! It signs how much somebody may store. At Azlin the payments site has it. Whoever runs a storage for his family or his company
//! has no such site: his key lies in the key store of his computer, and he signs invitations with it
//! ([`super::account_invite`]).
//!
//! The servers believe the payments keys that the signed map names. So [`name_first`] puts the public half into the first map,
//! and nobody can open an account before that.
//!
//! *Example:* the computer with the key burns. `azctl map payments-key set` on the new one makes another key and names it in the
//! draft, and `azctl map apply` tells the servers. What the old key has signed goes on counting: every account keeps its plan.

use azlin_creds::{SeedSigner, Signer};
use azlin_keycert::SignerRevocation;
use azlin_keys::OsEntropy;
use azlin_proto::placement::address::fingerprint;
use azlin_proto::placement::map::{ClusterMap, PaymentsKey};
use azlin_proto::placement::sign::PublicKeys;
use azlin_proto::{b64, b64_decode};
use azlin_regbase::{AnchorSet, DocumentKey, KeyWindow, LeaderTime, SignerPublic};
use azul_crypto::registry::SUITE_STRONG_1024;

use super::config::secret_name;
use super::{keychain, map, out};

const WHAT: &str = "the payments key";

/// What the key store calls it.
fn key_name(env: &str) -> String {
    secret_name(env, "payments-key")
}

/// Whether a map got its first payments key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum First {
    /// The one of this computer. The code is for the operator, who sees it again in the plan of the map.
    Named { code: String },
    /// It names one already: this one, or that of a payments site.
    HasOne,
}

/// Names the payments key of this computer in `map`, when that names none that is good for longer. The key is made when there is
/// none, and it is in the key store before it is in the map.
///
/// `azctl servers add` calls this for the first server of a cluster.
///
/// # Errors
/// The key store does not answer or does not take the new key. Or the key was replaced before.
pub fn name_first(map: &mut ClusterMap, env: &str, now: i64) -> anyhow::Result<First> {
    if map.payments.iter().any(|one| one.until.is_none()) {
        return Ok(First::HasOne);
    }
    let public = own_or_new(env)?;
    map::name_payments_key(map, &public, now)?;
    Ok(First::Named {
        code: fingerprint(&public.signer_id()),
    })
}

/// The public half of the payments key of this computer, for `azctl map payments-key set` without a file. The key is made when there is
/// none.
///
/// # Errors
/// The key store does not answer or does not take the new key.
pub fn own_or_new(env: &str) -> anyhow::Result<PublicKeys> {
    let name = key_name(env);
    let (entry, _) = keychain::kept_or_made(&name, WHAT, || {
        let key = DocumentKey::generate(&mut OsEntropy)
            .map_err(|why| out::err(out::FAILED, format!("{WHAT} could not be made: {why}")))?;
        Ok(b64(&key.secret()))
    })?;
    public_of(&read(&name, &entry)?)
}

/// The payments key of this computer, when the servers of `map` believe it at `now`.
///
/// # Errors
/// This computer has none, or the map does not name it. The storage would refuse what it signs.
pub(crate) fn own_in(env: &str, map: &ClusterMap, now: i64) -> anyhow::Result<SeedSigner> {
    let name = key_name(env);
    let key = match keychain::read(&name) {
        keychain::Read::Found(entry) => read(&name, &entry)?,
        keychain::Read::Absent => {
            return Err(out::err(
                out::NOT_CONFIGURED,
                format!("this computer has no payments key of {env}, so it can sign no plan for anybody. `azctl map payments-key set` makes one and names it in the draft, and `azctl map apply` tells the servers. If another computer has the key, run this there"),
            ))
        }
        keychain::Read::Failed(why) => return Err(keychain::not_read(WHAT, &why)),
    };
    let public = public_of(&key)?;
    let counts = map.payments.iter().any(|one| {
        one.key == public && one.from <= now && one.until.is_none_or(|until| now < until)
    });
    if !counts {
        return Err(out::err(
            out::REFUSED,
            format!(
                "the map of cluster {} does not name the payments key of this computer ({}), so the servers would refuse what it signs. `azctl map payments-key set` names it in the draft, and `azctl map apply` tells the servers",
                map.cluster,
                fingerprint(&public.signer_id())
            ),
        ));
    }
    Ok(key)
}

/// The payments keys that the servers of `map` believe, and since when. `ended` are the words of the operator about stolen keys: the map
/// goes on naming such a key until its day, and what it signed since the theft counts for nobody.
pub(crate) fn anchors_of(map: &ClusterMap, ended: &[SignerRevocation]) -> AnchorSet {
    let at = |second: i64| LeaderTime::from_secs(u64::try_from(second).unwrap_or(0));
    // one that cannot be read signs for nobody
    let window = |one: &PaymentsKey| {
        let public = SignerPublic::new(SUITE_STRONG_1024, &one.key.to_bytes()).ok()?;
        let ends = ended.iter().filter(|end| end.key == public.id());
        Some(KeyWindow {
            not_before: at(one.from),
            not_after: one.until.map(at),
            revoked_from: ends.map(|end| at(end.from.get())).min(),
            public,
        })
    };
    AnchorSet {
        payments: map.payments.iter().filter_map(window).collect(),
        ..AnchorSet::empty()
    }
}

fn read(name: &str, entry: &str) -> anyhow::Result<SeedSigner> {
    b64_decode(entry.trim())
        .and_then(|secret| SeedSigner::from_secret(&secret).ok())
        .ok_or_else(|| keychain::not_read(WHAT, &format!("{name} is no key that signs")))
}

/// The public half as a map has it.
fn public_of(key: &SeedSigner) -> anyhow::Result<PublicKeys> {
    PublicKeys::from_signer(&key.public().to_bytes())
        .map_err(|_| out::err(out::FAILED, format!("{WHAT} is of a kind that no map has")))
}

#[cfg(test)]
#[path = "payments_key_tests.rs"]
pub(crate) mod tests;
