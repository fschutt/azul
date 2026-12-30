//! The two keys of the store on a server.
//!
//! The seed of a server stays with the program that keeps its keys. The store reads what strangers send, so it gets only what its own rows and
//! files need: the key that signs its rows in the control database, and the one from which the names of its disks come. Both come one way out
//! of the seed. An example: a store that was taken over can sign a wrong temperature of its own disk, and it cannot open the key of a customer
//! that was sealed to the server.

use serde::{Deserialize, Serialize};

use super::{serde_b64, Seed};
use crate::b64;

/// What the store of one server has of its keys.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoreKeys {
    /// The Ed25519 key behind `nodes.sign_pubkey`.
    #[serde(with = "serde_b64")]
    identity: [u8; 32],
    /// Makes the tag of a disk out of its serial number.
    #[serde(with = "serde_b64")]
    disks: [u8; 32],
}

/// A key does not belong into a log.
impl std::fmt::Debug for StoreKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("StoreKeys(..)")
    }
}

impl StoreKeys {
    /// The key that signs the rows of this server.
    #[must_use]
    pub fn identity(&self) -> ed25519_dalek::SigningKey {
        ed25519_dalek::SigningKey::from_bytes(&self.identity)
    }

    /// Its public half as `nodes.sign_pubkey` has it, base64.
    #[must_use]
    pub fn sign_pubkey(&self) -> String {
        b64(self.identity().verifying_key().as_bytes())
    }

    /// The key for the tags of the disks ([`crate::inventory::disk_tag`]).
    pub(crate) const fn disks(&self) -> &[u8; 32] {
        &self.disks
    }
}

/// Whoever has the keys of a store: the store itself, and the seed, from which they come.
pub trait HasStoreKeys {
    fn store_keys(&self) -> StoreKeys;
}

impl HasStoreKeys for StoreKeys {
    fn store_keys(&self) -> StoreKeys {
        self.clone()
    }
}

impl HasStoreKeys for Seed {
    fn store_keys(&self) -> StoreKeys {
        StoreKeys {
            identity: self.identity().to_bytes(),
            disks: blake3::derive_key("azlin disk tag v1", &self.0),
        }
    }
}

#[cfg(test)]
#[path = "store_test.rs"]
mod tests;
