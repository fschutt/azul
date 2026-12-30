//! What lets a person in at a server: the SSH keys of its accounts ([`super::accounts`]), and the keys that may give orders to the program that runs as
//! root there ([`super::signers`]). Whoever leaves loses both. The key for orders would be enough to get everything back: an order puts an SSH key into
//! the file of an account.
//!
//! ```text
//! look:  Look; Accounts::Look
//! take:  SetKeys, and a Look that says who is in the list now; then the SSH keys, as OwnedServer::take_from_accounts does it
//! ```
//!
//! The keys for orders go first. A server takes a change of its list also while another change waits for its yes, and the orders about SSH keys not: an
//! administrator who leaves could hold up the removal with a lock down that he does not confirm.

use azlin_orders::{frame, Digest, Rng, Role};
use azlin_root::Order;

use super::{
    signers::{Entry as Signer, Signers},
    Known, OwnedServer,
};
use crate::{
    access::{
        model::{Book, Entry, Place, Ref, RefKind, Seen, MAX_REFS},
        seam::{Off, Taken},
    },
    words::Words,
};

/// The key of a computer, as the page of the access shows it.
#[must_use]
pub fn item_of(signer: &Signer) -> Ref {
    Ref::new(RefKind::OrderKey, signer.key.print().to_string(), signer.name.as_str())
}

/// Notes in the book that the key of this computer is `person`'s, who works here. When they leave, another administrator is not asked whose key it is.
/// A key that somebody said is another person's stays with that one.
pub fn note_own(book: &mut Book, server: &str, signers: &Signers, person: &str) {
    let place = Place::Shell { server: server.to_string() };
    let listed: Vec<Ref> = signers.entries().map(item_of).collect();
    book.forget_unlisted(&place, RefKind::OrderKey, &listed);
    if let Some(own) = signers.own() {
        book.hold(&place, item_of(own), person);
    }
}

fn is_listed(signers: &Signers, item: &Ref) -> bool {
    signers.entries().any(|signer| item_of(signer).same(item))
}

impl OwnedServer<'_> {
    fn signers(&self, known: &mut Known, rng: &mut dyn Rng) -> Result<Signers, Off> {
        let sent = self.with(|sender| sender.frame::<Order>(known, frame::Order::Look, &[], rng));
        match self.done(sent, |no| self.refused(&no)).map_err(Off::unreachable)? {
            frame::Done::Looked(looked) => Ok(Signers::of(looked, self.keys)),
            frame::Done::KeysSet | frame::Done::Kept | frame::Done::Replaced { .. } => Err(Off::unreachable(self.no_answer())),
        }
    }

    /// What [`OwnedServer::look_at_accounts`] finds, and the keys that may give orders. The keys of this computer are in neither.
    ///
    /// # Errors
    ///
    /// The server cannot be reached, or does not answer one of the two questions.
    pub fn look_at_ways_in(&self, known: &mut Known, keep: &str, rng: &mut dyn Rng) -> Result<Seen, Off> {
        let signers = self.signers(known, rng)?;
        let mut seen = self.look_at_accounts(known, keep, rng)?;
        // The name is what the computer said of itself. It is shown, and it says nothing about whose key it is.
        let mut entries: Vec<Entry> = signers.unknown().map(|signer| Entry { item: item_of(signer), person: None, made_at: None }).collect();
        entries.append(&mut seen.entries);
        seen.cut |= entries.len() > MAX_REFS;
        entries.truncate(MAX_REFS);
        Ok(Seen { entries, ..seen })
    }

    /// Takes these keys out of the list of the server, all at once.
    fn take_order_keys(&self, known: &mut Known, items: &[Ref], rng: &mut dyn Rng) -> Result<Taken, Off> {
        if items.is_empty() {
            return Ok(Taken::default());
        }
        let before = self.signers(known, rng)?;
        if before.own().is_some_and(|own| items.iter().any(|item| item_of(own).same(item))) {
            return Err(Off::refused(Words::new("azworkspace-access-shell-own")));
        }
        let keys: Vec<Digest> = before.unknown().filter(|signer| items.iter().any(|item| item_of(signer).same(item))).map(|signer| signer.key.print()).collect();
        let (now, stays) = match (keys.is_empty(), before.role()) {
            (true, _) => (before, None),
            // The server would say no. The SSH keys go all the same, and the step stays open until an owner has done the rest.
            (false, Role::Admin) => (before, Some(self.words("azworkspace-orders-only-owner"))),
            (false, Role::Owner) => {
                self.take_all_out(known, &before, &keys, rng).map_err(Off::unreachable)?;
                (self.signers(known, rng)?, None)
            }
        };
        let (left, gone) = items.iter().cloned().partition(|item| is_listed(&now, item));
        Ok(Taken { gone, left, stays, ..Taken::default() })
    }

    /// Takes away the keys among `items` that may give orders, and then everything that [`OwnedServer::take_from_accounts`] takes away.
    ///
    /// # Errors
    ///
    /// Those of [`OwnedServer::take_from_accounts`]. The keys for orders may be gone then, and it can be done again.
    pub fn take_ways_in(&self, known: &mut Known, keep: &str, items: &[Ref], rng: &mut dyn Rng) -> Result<Taken, Off> {
        let (order_keys, others): (Vec<Ref>, Vec<Ref>) = items.iter().cloned().partition(|item| item.kind == RefKind::OrderKey);
        let orders = self.take_order_keys(known, &order_keys, rng)?;
        let mut taken = self.take_from_accounts(known, keep, &others, rng)?;
        // an SSH key that is still there is said first
        taken.stays = orders.stays.filter(|_| taken.left.is_empty());
        taken.gone.extend(orders.gone);
        taken.left.extend(orders.left);
        Ok(taken)
    }
}

#[cfg(test)]
#[path = "ways_in_test.rs"]
mod ways_in_test;
