//! What a stranger brings: a credential that another storage has signed.
//!
//! Everybody can run a storage, and its key signs what its owner wants: also "this is a device of Anna's account,
//! until eight o'clock". A credential is made here with the functions that every storage uses, for the right
//! account, the right member and the right device, and the device holds the right key for it. Only the storage is
//! another one. Its key stands in no map of the cluster under test, so no node may take its word.

use std::time::{SystemTime, UNIX_EPOCH};

use azlin_creds::{certify, CredentialIssuer, GrantClaims, Holder, SeedSigner, Signer};
use azlin_keys::{ChainSeq, OsEntropy};
use azlin_proto::units::Secs;
use azlin_regbase::{
    AccountId, AnchorSet, CredentialNonce, DocumentKey, KeyEpoch, KeyWindow, LeaderTime,
    MetaGroupId, Place, PolicyEpoch,
};
use azlin_seams::{hash48, RestoreEpoch};
use azlin_space_log::Author;

/// The metadata group for which the key of the other storage signs. The one of the cluster under test has the same
/// number, so it is not the number that keeps the credential out.
const GROUP: MetaGroupId = MetaGroupId::FIRST;
/// How long the credential is good. A node refuses one that is good for longer than its rules allow, and that would
/// be another reason than the one that is tested.
const GOOD_FOR: Secs = Secs::new(600);

/// What went wrong while a key or a credential was made. It says nothing about the storage.
fn fault(what: &'static str) -> impl Fn(&dyn std::fmt::Debug) -> String {
    move |why| format!("{what}: {why:?}")
}

fn at(since_1970: Secs) -> LeaderTime {
    LeaderTime::from_secs(since_1970.get())
}

/// A credential for the device of `author`, whose key is `key`, signed by a storage that nobody here knows.
///
/// # Errors
/// The system gives no random bytes, or its clock stands before 1970.
pub fn of_another_storage(
    account: &AccountId,
    author: &Author,
    key: &DocumentKey,
) -> Result<Vec<u8>, String> {
    let rng = &mut OsEntropy;
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let now = now.map_err(|e| format!("the clock of this computer: {e}"))?;
    let now = Secs::from_duration(now);
    let new_key = |e| fault("a key of the other storage")(&e);
    let identity = SeedSigner::generate(rng).map_err(new_key)?;
    let signer = SeedSigner::generate(rng).map_err(new_key)?;
    let from = at(now.saturating_sub(Secs::hours(1)));
    let certificate = certify(
        &identity,
        GROUP,
        KeyEpoch::new(1),
        signer.public(),
        from,
        at(now.saturating_add(Secs::hours(1))),
        rng,
    )
    .map_err(|e| fault("the certificate of the other storage")(&e))?;
    let window = KeyWindow {
        public: identity.public(),
        not_before: from,
        not_after: None,
        revoked_from: None,
    };
    // what the servers of the other storage trust
    let anchors = AnchorSet {
        identity: vec![(GROUP, window)],
        ..AnchorSet::empty()
    };
    let grant = GrantClaims {
        account: *account,
        member: author.member,
        device: Some(author.device),
        holder: Holder::Key(key.public().id()),
        policy_epoch: PolicyEpoch::new(1),
        scopes: None,
        issued_at: at(now),
        expires_at: at(now.saturating_add(GOOD_FOR)),
        nonce: CredentialNonce::generate(rng).map_err(|e| fault("a number")(&e))?,
        sso: None,
        hardware: None,
        place: Place {
            seq: ChainSeq::MIN,
            hash: hash48("azctl test native, another team log", &[account.as_bytes()]),
            restores: RestoreEpoch::ZERO,
        },
    };
    let issuer = CredentialIssuer::new(&signer, certificate, &anchors, at(now), rng)
        .map_err(|e| fault("the issuer of the other storage")(&e))?;
    let credential = issuer
        .issue(grant, rng)
        .map_err(|e| fault("the credential")(&e))?;
    credential.encode().map_err(|e| fault("the credential")(&e))
}
