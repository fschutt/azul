//! Which computers may give orders to a server, by its own list.
//!
//! The server says it with every look, so a key that somebody put there is seen the next time that this app does anything on the server, and not only
//! when a person leaves.

pub use azlin_orders::{frame::LastOrder, Digest, Entry, Keys, PublicKey, Role};
use azlin_orders::{
    frame::{self, Looked},
    prove, Line, NoKeys, Proof, Rng,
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

    /// All of them, with this computer.
    pub(crate) fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.keys.entries().iter()
    }

    /// The line of this computer. `None`: the server knows it by a key that it had before.
    #[must_use]
    pub fn own(&self) -> Option<&Entry> {
        self.entries().find(|entry| entry.key.print() == self.own)
    }

    /// The computers that may give orders and are not this one. The app has let none of them in, so a person has to say who they are.
    pub fn unknown(&self) -> impl Iterator<Item = &Entry> {
        self.keys.entries().iter().filter(|entry| entry.key.print() != self.own)
    }

    /// Whether this computer may take one of them out.
    #[must_use]
    pub fn role(&self) -> Role {
        self.own().map_or(Role::Admin, |entry| entry.role)
    }

    /// The name of the computer that gave the last order, when it was not this one.
    #[must_use]
    pub fn last_by(&self) -> Option<&str> {
        match &self.last {
            LastOrder::Was(last) if last.by.key != self.own => Some(last.by.name.as_str()),
            LastOrder::Was(_) | LastOrder::None => None,
        }
    }

    /// The list without these keys.
    ///
    /// # Errors
    ///
    /// [`NoKeys::NoOwner`]: no owner is left.
    pub fn without(&self, keys: &[Digest]) -> Result<Signers, NoKeys> {
        let stay: Vec<Entry> = self.entries().filter(|entry| !keys.contains(&entry.key.print())).cloned().collect();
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
        self.take_all_out(known, signers, &[key], rng)
    }

    pub(super) fn take_all_out(&self, known: &mut Known, signers: &Signers, keys: &[Digest], rng: &mut dyn Rng) -> Outcome<Signers> {
        let after = signers.without(keys).map_err(|why| self.refused(&why))?;
        let lines = after.keys.entries().iter().cloned().map(|entry| Line { entry, proof: Proof::WasThere }).collect();
        self.set_list(known, signers, lines, rng)?;
        Ok(after)
    }

    /// Puts the key `new` in the place of the one that signs here: from then on the server takes no order of the old one, wherever a copy of it is.
    ///
    /// # Errors
    ///
    /// The words of the connection, or `azworkspace-orders-<reason>`: only an owner may change the list.
    pub(crate) fn change_key(&self, known: &mut Known, signers: &Signers, new: &SigningKeys, rng: &mut dyn Rng) -> Outcome<Signers> {
        let key = PublicKey::of(&new.verify_keys());
        let mut lines = Vec::new();
        for entry in signers.keys.entries() {
            lines.push(if entry.key.print() == signers.own {
                let proof = prove(known.server, entry.role, new, rng).ok_or_else(|| self.refused(&"NotSigned"))?;
                Line { entry: Entry { name: self.name.into(), role: entry.role, key: key.clone() }, proof: Proof::Signed(proof) }
            } else {
                Line { entry: entry.clone(), proof: Proof::WasThere }
            });
        }
        let keys = Keys::try_from(lines.iter().map(|line| line.entry.clone()).collect::<Vec<Entry>>()).map_err(|why| self.refused(&why))?;
        self.set_list(known, signers, lines, rng)?;
        Ok(Signers { keys, own: key.print(), last: signers.last.clone() })
    }

    /// `seen`: the list that `lines` began as.
    fn set_list(&self, known: &mut Known, seen: &Signers, lines: Vec<Line>, rng: &mut dyn Rng) -> Outcome<()> {
        let of_no = |no: frame::No| match no {
            frame::No::ListChanged => self.words("azworkspace-orders-list-changed"),
            no => self.refused(&no),
        };
        match self.done(self.with(|sender| sender.set_keys::<Order>(known, &seen.keys, lines, rng)), of_no)? {
            frame::Done::KeysSet => Ok(()),
            frame::Done::Looked(_) | frame::Done::Kept | frame::Done::Replaced { .. } => Err::<(), Words>(self.no_answer()),
        }
    }
}

#[cfg(test)]
#[path = "signers_test.rs"]
mod signers_test;
