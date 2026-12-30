//! What a server asks when somebody shows it a credential: which identity keys count now, and whether the key that signed the credential
//! is the one that the group uses.
//!
//! Every server asks this, not only the one that leads the group and not only a voter. The numbers that it goes by are its own ones, in the
//! file beside its database ([`super::pins`]).
//!
//! An example of why the second question is asked: server 4 was taken out of the cluster and has kept the identity key of the group, which
//! it held as a voter. With it, it can vouch for a credential key of its own, and that chain of signatures is right. The registry knows
//! another key by this number, so nobody gets in with it.

use azlin_regbase::{AnchorSet, LeaderTime, SignerId};
use azlin_registry::check::{identity_keys_now, SignedWith};
use azlin_registry::dispatch::map::identity_keys;
use azlin_registry::keys::{credential_key_standing, KeyStanding};

use super::here::{Keys, NoStep};
use crate::s3d::map::MapState;

impl Keys {
    /// The identity keys that count now: those of the newest signed map, whether this server or the registry has it.
    ///
    /// # Errors
    /// The database or the keyholder does not answer now. That says something about this server and not about a credential.
    pub async fn identity_keys_now(&self) -> Result<AnchorSet, NoStep> {
        let own = of_the_own_map(self.maps())?;
        self.with_numbers(move |view, _| identity_keys_now(view, own.as_ref()))
            .await
    }

    /// How the key `key` stands that has signed a credential. `signed` is what its certificate says: the group and the number.
    ///
    /// # Errors
    /// See [`Keys::identity_keys_now`].
    pub async fn standing(
        &self,
        signed: SignedWith,
        key: SignerId,
        now: LeaderTime,
    ) -> Result<KeyStanding, NoStep> {
        self.with_numbers(move |view, numbers| {
            let SignedWith { group, epoch } = signed;
            credential_key_standing(&view, numbers, group, epoch, &key, now)
        })
        .await
    }
}

/// The identity keys of the newest map that this server has read. `None`: it has read none yet.
fn of_the_own_map(maps: &MapState) -> Result<Option<AnchorSet>, NoStep> {
    let Some(current) = maps.current() else {
        return Ok(None);
    };
    let mark = current.memory.mark();
    let mark = mark.map_err(|why| NoStep::Fault(why.to_string()))?;
    let keys = identity_keys(&current.map, mark);
    keys.map(Some)
        .map_err(|why| NoStep::Fault(format!("the keys in the own map: {why:?}")))
}

#[cfg(test)]
#[path = "standing_test.rs"]
mod tests;
