//! The founding of a cluster, and the replacement of its map key by the root key.
//!
//! An example: the laptop with the map key is stolen. The operator types the kit into another one. The root key in it vouches for map
//! key 1, and says that no key below 1 signs any more. Every server and every app takes the word of the root, whose name they know from
//! the beginning. No connection text changes.

use azlin_proto::placement::sign::{key_trust, Issuer, KeyRow, MapKey, MapTrust, RootKey, Uses};
use azlin_proto::units::UnixSecs;
use azul_crypto::Rng;

use crate::kit::{About, KitError, RecoveryKit};

/// What the operator's computer keeps of a cluster that was just founded. The root key is not among it: its only place is the kit.
#[derive(Debug)]
pub struct Founded {
    /// The name of the root key and of the cluster: what every connection text and every node.toml names.
    pub issuer: Issuer,
    /// Map key 0, for the keychain.
    pub map_key: MapKey,
    /// The word of the root for it, for the table `map_keys`.
    pub row: KeyRow,
}

/// Makes the keys of a new cluster. The root key goes into the kit and nowhere else, so whoever drops the kit unsaved has no cluster.
///
/// # Errors
/// As [`RecoveryKit::make`].
pub fn found(about: About, rng: &mut dyn Rng) -> Result<(Founded, RecoveryKit), KitError> {
    let begins = about.made.get();
    let root = RootKey::from_seed(crate::kit::random_seed(rng)?.expose())?;
    let issuer = Issuer {
        root: root.id(),
        cluster: about.cluster,
    };
    let map_key = MapKey::from_seed(0, issuer, crate::kit::random_seed(rng)?.expose())?;
    let row = root.vouch(&map_key, Uses::ALL, 0, begins)?;
    let founded = Founded {
        issuer,
        map_key,
        row,
    };
    Ok((founded, RecoveryKit::make(about, root, rng)?))
}

/// What happened to the last map key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gone {
    /// It burnt with the computer: nobody has it. In a running cluster what it signed counts for one more day, in which `azctl` signs it
    /// again.
    Lost,
    /// Somebody else may have it. It ends at once, with every key before it.
    Stolen,
}

/// What is known of the map keys before the next one is made.
#[derive(Debug, Clone, Copy)]
pub enum KnownKeys<'a> {
    /// The rows of the table `map_keys` of the running cluster: the newest key is among them.
    Running(&'a [KeyRow]),
    /// The rows out of a copy. A key that was made after the copy is not among them.
    FromACopy(&'a [KeyRow]),
    /// There are no rows. This is the highest number that an app or a server names.
    HighestSeen(u32),
}

/// How many numbers are left out after a copy. An app that saw a map key 3 which the copy does not know would refuse another key 3 for
/// ever. A cluster changes its map key a few times in its life, so a hundred is far above every number that was given out.
pub const GAP_AFTER_A_COPY: u32 = 100;

/// Where the new map key comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MadeFrom {
    /// It is the one that lay in the kit.
    TheKit,
    /// The one in the kit was in use already, or could have been, so this one was made now. A new kit has to be printed.
    Now,
}

/// A map key that takes the place of the last one.
#[derive(Debug)]
pub struct NewMapKey {
    pub key: MapKey,
    /// The word of the root for it, for the table `map_keys`.
    pub row: KeyRow,
    pub from: MadeFrom,
}

impl RecoveryKit {
    pub(crate) fn next_is_used(&self, known: &MapTrust) -> bool {
        // the number is not part of the name of a key, so any number gives the name
        MapKey::from_seed(0, self.issuer(), self.next_map_key().expose()).is_ok_and(|next| {
            let next = next.public().map_key_id();
            known
                .trusted()
                .iter()
                .any(|pin| pin.key.map_key_id() == next)
        })
    }

    /// The next map key, with the word of the root for it: it signs from `now` on.
    ///
    /// Only rows that this root vouches for count, so a row that somebody wrote into the database moves no number.
    ///
    /// # Errors
    /// No map key is known: then its number would be a guess, and the number of a key that an app has seen already locks the app out.
    /// Or there is no number left, or the random source fails.
    pub fn new_map_key(
        &self,
        known: KnownKeys<'_>,
        gone: Gone,
        now: UnixSecs,
        rng: &mut dyn Rng,
    ) -> Result<NewMapKey, KitError> {
        let (trust, gap) = match known {
            KnownKeys::Running(rows) => (key_trust(Some(&self.issuer()), &[], rows), 1),
            KnownKeys::FromACopy(rows) => {
                (key_trust(Some(&self.issuer()), &[], rows), GAP_AFTER_A_COPY)
            }
            KnownKeys::HighestSeen(_) => (MapTrust::default(), GAP_AFTER_A_COPY),
        };
        let highest = match known {
            KnownKeys::Running(_) | KnownKeys::FromACopy(_) => {
                trust.newest().ok_or(KitError::NoKeyKnown)?
            }
            KnownKeys::HighestSeen(highest) => highest,
        };
        let gen = highest.checked_add(gap).ok_or(KitError::NumbersUsedUp)?;
        // the key of the kit counts only when it is certain that nobody has used it: after a copy it could be the very key that was
        // stolen, made and lost after the copy
        let fresh = match known {
            KnownKeys::Running(_) => !self.next_is_used(&trust),
            KnownKeys::FromACopy(_) | KnownKeys::HighestSeen(_) => false,
        };
        let (seed, from) = if fresh {
            (self.next_map_key().duplicate(), MadeFrom::TheKit)
        } else {
            (crate::kit::random_seed(rng)?, MadeFrom::Now)
        };
        let key = MapKey::from_seed(gen, self.issuer(), seed.expose())?;
        // a clock that is behind must not let the new key begin before the last one
        let last_began = trust.trusted().iter().map(|pin| pin.activated_at).max();
        let begins = now.get().max(last_began.unwrap_or(i64::MIN));
        let lowest = match (gone, known) {
            // what the root has ended stays ended
            (Gone::Lost, KnownKeys::Running(_)) => trust.lowest(),
            // the copy cannot say which keys were ended after it, so no key before this one signs beside it
            (Gone::Lost, KnownKeys::FromACopy(_) | KnownKeys::HighestSeen(_))
            | (Gone::Stolen, _) => gen,
        };
        let row = self.root_key().vouch(&key, Uses::ALL, lowest, begins)?;
        Ok(NewMapKey { key, row, from })
    }
}

#[cfg(test)]
#[path = "root_test.rs"]
mod tests;
