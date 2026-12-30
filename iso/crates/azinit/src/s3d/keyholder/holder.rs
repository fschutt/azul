//! Opens and seals the keys of the metadata group with the node's own key ([`KeyHolder`]).
//!
//! Who gets a copy is decided here and by nothing but the newest signed map: a server that it names as a member that may vote, and sealed
//! to the box key that it names for this server. Two examples. Server 3 was removed, then the database is set back to last week, and its
//! list of voters has server 3 again: the map says "removed", so server 3 gets no copy of a new key. Somebody puts his own key into the
//! place of server 2's: the map has the hash of another one, so it is refused.

use std::sync::Arc;

use azlin_keys::Entropy;
use azlin_proto::keys::{seal_strong, strong_public_of, BoxKey, Seed};
use azlin_proto::placement::map::{ClusterMap, Server};
use azlin_proto::placement::ServerId;
use azlin_regbase::{DocumentKey, SealedBlob, VoterId};
use azlin_registry::keys::{HolderError, KeyHolder, SealLabel};

use super::others::{NotItsKey, Others};
use super::words::Disputed;
use crate::s3d::map::MapState;

/// The node's own key, the public keys of the other voters, and the maps that say for whom it seals.
pub struct Holder {
    me: ServerId,
    key: BoxKey,
    others: Others,
    maps: Arc<MapState>,
}

/// The number of a server as the registry has it.
fn voter(server: ServerId) -> VoterId {
    VoterId::new(u64::from(server))
}

/// The server that `map` names as `to`, when it may vote.
fn may_vote(map: &ClusterMap, to: VoterId) -> Option<&Server> {
    map.eligible().find(|server| voter(server.id) == to)
}

impl Holder {
    pub fn new(seed: &Seed, me: ServerId, others: Others, maps: Arc<MapState>) -> Holder {
        Holder {
            me,
            key: seed.box_key(),
            others,
            maps,
        }
    }

    pub const fn key(&self) -> &BoxKey {
        &self.key
    }

    /// The holder for a question of somebody who knows two maps with one number, or does not. This server may have seen only one of them.
    #[must_use]
    pub const fn under(&self, disputed: Disputed) -> Under<'_> {
        Under {
            holder: self,
            disputed,
        }
    }

    /// Those of `voters` to which nothing can be sealed before they have shown their box key.
    pub fn to_ask(&self, voters: &[VoterId]) -> Vec<ServerId> {
        let Some(current) = self.maps.current() else {
            return Vec::new();
        };
        let named = voters.iter().filter(|to| **to != self.me());
        let named = named.filter_map(|to| may_vote(&current.map, *to));
        let unknown = named.filter(|server| self.others.of(server).is_none());
        unknown.map(|server| server.id).collect()
    }

    /// Keeps the box key that `server` has shown.
    ///
    /// # Errors
    /// The newest map names another key for it, or does not let it vote.
    pub fn showed(&self, server: ServerId, key: &str) -> Result<(), NotItsKey> {
        let current = self.maps.current().ok_or(NotItsKey::NoVoter)?;
        let named = may_vote(&current.map, voter(server)).ok_or(NotItsKey::NoVoter)?;
        self.others.keep(&current.map, named, key)
    }

    /// The public key to which something is sealed for `to`.
    ///
    /// While two maps with one number are open nobody but this server gets a copy: by the map that turns out to count, the other one may
    /// be removed.
    fn sealed_to(&self, to: VoterId) -> Result<String, HolderError> {
        let current = self.maps.current().ok_or(HolderError::Unavailable)?;
        let server = may_vote(&current.map, to).ok_or(HolderError::UnknownVoter)?;
        if to == self.me() {
            let key = self.key.public_b64();
            let public = strong_public_of(&key).map_err(|_| HolderError::Unavailable)?;
            // the map has another key under this server's number, so this server is not the one that the operator let in
            let named = server.takes_secrets_by(&public);
            return named.map(|()| key).map_err(|_| HolderError::UnknownVoter);
        }
        if self.maps.dispute().is_some() {
            return Err(HolderError::Unavailable);
        }
        self.others.of(server).ok_or(HolderError::Unavailable)
    }
}

impl KeyHolder for Holder {
    fn me(&self) -> VoterId {
        voter(self.me)
    }

    fn open_own(&self, label: &SealLabel, blob: &SealedBlob) -> Result<DocumentKey, HolderError> {
        if label.voter != self.me() {
            return Err(HolderError::NotForMe);
        }
        let secret = self.key.open_strong(&label.to_bytes(), blob.as_bytes());
        let secret = secret.map_err(|_| HolderError::Broken)?;
        Ok(DocumentKey::from_secret(&secret)?)
    }

    /// The random bytes of the envelope come from the operating system and not from `_ent`: the seal of azlin-crypto draws its own.
    fn seal_to(
        &self,
        label: &SealLabel,
        key: &DocumentKey,
        _ent: &mut dyn Entropy,
    ) -> Result<SealedBlob, HolderError> {
        let to = self.sealed_to(label.voter)?;
        let sealed = seal_strong(&to, &label.to_bytes(), &key.secret());
        let sealed = sealed.map_err(|_| HolderError::Unavailable)?;
        SealedBlob::new(sealed).map_err(|_| HolderError::Unavailable)
    }
}

/// A [`Holder`] for one question ([`Holder::under`]).
pub struct Under<'a> {
    holder: &'a Holder,
    disputed: Disputed,
}

impl KeyHolder for Under<'_> {
    fn me(&self) -> VoterId {
        self.holder.me()
    }

    fn open_own(&self, label: &SealLabel, blob: &SealedBlob) -> Result<DocumentKey, HolderError> {
        self.holder.open_own(label, blob)
    }

    fn seal_to(
        &self,
        label: &SealLabel,
        key: &DocumentKey,
        ent: &mut dyn Entropy,
    ) -> Result<SealedBlob, HolderError> {
        match self.disputed {
            Disputed::Yes if label.voter != self.me() => Err(HolderError::Unavailable),
            Disputed::Yes | Disputed::No => self.holder.seal_to(label, key, ent),
        }
    }
}

#[cfg(test)]
#[path = "holder_test.rs"]
mod tests;
