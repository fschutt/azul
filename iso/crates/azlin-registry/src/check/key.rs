//! Whether the group uses the key that signed a credential.
//!
//! A credential is good by itself when an identity key of the metadata group vouches for the key that signed
//! it (`azlin_creds::verify_credential_bytes`). Three things beside that are asked of the registry:
//!
//! | when | what | example of a credential that is refused |
//! |---|---|---|
//! | a connection begins | which identity keys count: [`identity_keys_now`] | the identity key was stolen, and the newest map names another one |
//! | a connection begins | is the key one of the group: [`credential_key_standing`](crate::keys::credential_key_standing) | a server that was taken out remembers the identity key, and vouches with it for a key of its own |
//! | at each request | was the key taken back since: [`may`](super::may) | the thief of a key has made himself a credential in the name of Anna, and his connection is still open |
//!
//! The first two are asked by the server on which the connection begins, with the numbers that it keeps
//! beside the database. The third one is asked by the leader again, so it needs the rows alone.

use azlin_regbase::{AnchorSet, AnchorsFrom, KeyEpoch, KeyWindow, MapBeside, MetaGroupId};

use crate::error::StoreError;
use crate::store::RegistryRead;

/// Which key signed a credential. Whether it is the group's own key with this number was asked when the
/// connection began.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SignedWith {
    /// The metadata group that gave the credential out.
    pub group: MetaGroupId,
    /// The number of its key.
    pub epoch: KeyEpoch,
}

/// The identity keys that count now: those of the newest signed map. `own` are the ones of the newest map
/// that this server has ([`identity_keys`](crate::dispatch::map::identity_keys)), and the registry has
/// those of the last map that the group has taken.
///
/// Example: the operator signs map 8 with a new identity key, and at this moment the group has no leader. A
/// server that has read map 8 goes by it at once, so the devices with a credential of the new key get in. A
/// server that was away for a week has map 7 on its disk and map 8 in its registry, and goes by map 8 too.
///
/// Only the identity keys are in the answer.
///
/// # Errors
///
/// A failed read. It is never "the keys of the own map", because the registry can have newer ones.
///
/// Caller: the server on which a connection begins, before it looks at the credential.
pub fn identity_keys_now(
    view: &(impl RegistryRead + ?Sized),
    own: Option<&AnchorSet>,
) -> Result<AnchorSet, StoreError> {
    let stored = view.anchors()?;
    let (identity, from) = match own {
        None => (stored.identity, stored.from),
        Some(own) => match beside(&stored, own) {
            MapBeside::Same | MapBeside::Newer => (stored.identity, stored.from),
            MapBeside::Older => (own.identity.clone(), own.from),
            MapBeside::AnotherWithThisNumber => (in_both(&stored, own), stored.from),
        },
    };
    Ok(AnchorSet {
        payments: Vec::new(),
        operator: Vec::new(),
        identity,
        from,
    })
}

/// What the map of the registry is to the own one of this server.
fn beside(stored: &AnchorSet, own: &AnchorSet) -> MapBeside {
    match &own.from {
        AnchorsFrom::Map(mark) => stored.from.beside(mark),
        // this server has read none, so the registry is not behind it
        AnchorsFrom::NoMap => MapBeside::Newer,
    }
}

/// The keys that both maps name, in the time that both give them.
///
/// Two operators have signed two maps with one number, and nobody with the root key has said yet which one
/// counts. One of the two can name a key that the other one has dropped because it was stolen. The people
/// still get in, because the key of today stands in both.
fn in_both(one: &AnchorSet, other: &AnchorSet) -> Vec<(MetaGroupId, KeyWindow)> {
    let mut both = Vec::new();
    for (group, key) in &one.identity {
        let same = other
            .identity
            .iter()
            .filter(|(of, too)| of == group && too.public == key.public);
        both.extend(same.map(|(_, too)| {
            let ends = [key.not_after, too.not_after];
            let window = KeyWindow {
                public: key.public.clone(),
                not_before: key.not_before.max(too.not_before),
                not_after: ends.into_iter().flatten().min(),
                revoked_from: None,
            };
            (*group, window)
        }));
    }
    both
}
