//! Opens and seals the keys of the metadata group with the node's own key ([`KeyHolder`]).
//!
//! Who gets a copy is decided here and by nothing but the newest signed map: a server that it names as a member that may vote. An example:
//! server 3 was removed, then the database is set back to last week, and its list of voters has server 3 again. The map says "removed", so
//! server 3 gets no copy of a new key.

use std::sync::Arc;

use azlin_keys::Entropy;
use azlin_proto::keys::{seal_strong, BoxKey, Seed};
use azlin_proto::placement::ServerId;
use azlin_regbase::{DocumentKey, SealedBlob, VoterId};
use azlin_registry::keys::{HolderError, KeyHolder, SealLabel};

use crate::s3d::map::MapState;

/// The node's own key and the maps that say for whom it seals.
pub struct Holder {
    me: ServerId,
    key: BoxKey,
    maps: Arc<MapState>,
}

/// The number of a server as the registry has it.
fn voter(server: ServerId) -> VoterId {
    VoterId::new(u64::from(server))
}

impl Holder {
    pub fn new(seed: &Seed, me: ServerId, maps: Arc<MapState>) -> Holder {
        Holder {
            me,
            key: seed.box_key(),
            maps,
        }
    }

    pub const fn server(&self) -> ServerId {
        self.me
    }

    pub const fn key(&self) -> &BoxKey {
        &self.key
    }

    /// The public key to which something is sealed for `to`.
    ///
    /// While two maps with one number are open nobody but this server gets a copy: by the map that turns out to count, the other one may
    /// be removed.
    fn sealed_to(&self, to: VoterId) -> Result<String, HolderError> {
        let current = self.maps.current().ok_or(HolderError::Unavailable)?;
        let mut may_vote = current.map.eligible();
        if !may_vote.any(|server| voter(server.id) == to) {
            return Err(HolderError::UnknownVoter);
        }
        if to == self.me() {
            return Ok(self.key.public_b64());
        }
        // the map does not name the box key of another server yet
        Err(HolderError::Unavailable)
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

#[cfg(test)]
#[path = "holder_test.rs"]
mod tests;
