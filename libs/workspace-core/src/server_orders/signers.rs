//! Which computers may give orders to a server, by its own list.
//!
//! The server says it with every look, so a key that somebody put there is seen the next time that this app does anything on the server, and not only
//! when a person leaves.

pub use azlin_orders::{frame::LastOrder, Digest, Entry, Keys, PublicKey, Role};
use azlin_orders::{
    frame::{self, Looked},
    Line, NoKeys, Proof, Rng,
};
use azlin_root::Order;
use azul_crypto::sig::SigningKeys;

use super::{Known, OwnedServer};
use crate::words::{Outcome, Words};

/// The list of one server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signers {
    keys: Keys,
    /// The short form of the key of this computer.
    own: Digest,
    last: LastOrder,
}

impl Signers {
    /// `own`: the short form of the key of this computer.
    #[must_use]
    pub fn new(keys: Keys, own: Digest, last: LastOrder) -> Signers {
        Signers { keys, own, last }
    }

    pub(crate) fn of(looked: Looked, own: &SigningKeys) -> Signers {
        Signers::new(looked.keys, PublicKey::of(&own.verify_keys()).print(), looked.last)
    }

    /// The computers that may give orders and are not this one. The app has let none of them in, so a person has to say who they are.
    pub fn unknown(&self) -> impl Iterator<Item = &Entry> {
        self.keys.entries().iter().filter(|entry| entry.key.print() != self.own)
    }

    /// Whether this computer may take one of them out.
    #[must_use]
    pub fn role(&self) -> Role {
        self.keys.entries().iter().find(|entry| entry.key.print() == self.own).map_or(Role::Admin, |entry| entry.role)
    }

    /// The name of the computer that gave the last order, when it was not this one.
    #[must_use]
    pub fn last_by(&self) -> Option<&str> {
        match &self.last {
            LastOrder::Was(last) if last.by.key != self.own => Some(last.by.name.as_str()),
            LastOrder::Was(_) | LastOrder::None => None,
        }
    }

    /// The list without this key.
    ///
    /// # Errors
    ///
    /// [`NoKeys::NoOwner`]: it is the key of the only owner.
    pub fn without(&self, key: Digest) -> Result<Signers, NoKeys> {
        let stay: Vec<Entry> = self.keys.entries().iter().filter(|entry| entry.key.print() != key).cloned().collect();
        Ok(Signers { keys: Keys::try_from(stay)?, ..self.clone() })
    }
}

impl OwnedServer<'_> {
    /// Takes a key out of the list of the server. From then on the server takes no order of it, also none that was signed before.
    ///
    /// `signers` is the list that the person saw. When somebody else changed it since, nothing happens and the person looks again.
    ///
    /// # Errors
    ///
    /// The words of the connection, or `azworkspace-orders-<reason>`.
    pub fn take_out(&self, known: &mut Known, signers: &Signers, key: Digest, rng: &mut dyn Rng) -> Outcome<Signers> {
        let after = signers.without(key).map_err(|why| self.refused(&why))?;
        let lines = after.keys.entries().iter().cloned().map(|entry| Line { entry, proof: Proof::WasThere }).collect();
        let of_no = |no: frame::No| match no {
            frame::No::ListChanged => self.words("azworkspace-orders-list-changed"),
            no => self.refused(&no),
        };
        match self.done(self.with(|sender| sender.set_keys::<Order>(known, &signers.keys, lines, rng)), of_no)? {
            frame::Done::KeysSet => Ok(after),
            frame::Done::Looked(_) | frame::Done::Kept | frame::Done::Replaced { .. } => Err::<Signers, Words>(self.no_answer()),
        }
    }
}

#[cfg(test)]
#[path = "signers_test.rs"]
mod signers_test;
