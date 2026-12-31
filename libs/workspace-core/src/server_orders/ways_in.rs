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
//! administrator who leaves could hold up the removal with a lock down that he does not confirm. When the list does not change, for example because an
//! administrator gives the order and not an owner, the SSH keys go all the same.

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
        let mut taken = Taken::default();
        let (own, items): (Vec<Ref>, Vec<Ref>) = items.iter().cloned().partition(|item| before.own().is_some_and(|own| item_of(own).same(item)));
        if !own.is_empty() {
            taken.stuck_with(own, Off::refused(Words::new("azworkspace-access-shell-own")));
        }
        let (listed, gone): (Vec<Ref>, Vec<Ref>) = items.into_iter().partition(|item| is_listed(&before, item));
        taken.gone = gone;
        if listed.is_empty() {
            return Ok(taken);
        }
        match before.role() {
            // The server would say no. The step stays open until an owner has done it.
            Role::Admin => taken.stuck_with(listed, Off::unreachable(self.words("azworkspace-orders-only-owner"))),
            Role::Owner => {
                let keys: Vec<Digest> = before.unknown().filter(|signer| listed.iter().any(|item| item_of(signer).same(item))).map(|signer| signer.key.print()).collect();
                // What counts is the list that the server has now, and not the one that was sent to it.
                match self.take_all_out(known, &before, &keys, rng).map_err(Off::unreachable).and_then(|_sent| self.signers(known, rng)) {
                    Ok(now) => {
                        let (left, gone): (Vec<Ref>, Vec<Ref>) = listed.into_iter().partition(|item| is_listed(&now, item));
                        taken.left = left;
                        taken.gone.extend(gone);
                    }
                    Err(off) => taken.stuck_with(listed, off),
                }
            }
        }
        Ok(taken)
    }

    /// Takes away the keys among `items` that may give orders, and everything that [`OwnedServer::take_from_accounts`] takes away.
    ///
    /// The two are independent: when the keys for orders cannot be taken out, the SSH keys and the accounts of the person go all the same, and the answer
    /// says what stays and why.
    pub fn take_ways_in(&self, known: &mut Known, keep: &str, items: &[Ref], rng: &mut dyn Rng) -> Taken {
        let (order_keys, others): (Vec<Ref>, Vec<Ref>) = items.iter().cloned().partition(|item| item.kind == RefKind::OrderKey);
        let orders = self.take_order_keys(known, &order_keys, rng);
        let mut taken = match self.take_from_accounts(known, keep, &others, rng) {
            Ok(taken) => taken,
            Err(off) => {
                let mut taken = Taken::default();
                taken.stuck_with(others, off);
                taken
            }
        };
        match orders {
            Ok(orders) => {
                taken.gone.extend(orders.gone);
                taken.left.extend(orders.left);
                orders.stuck.into_iter().for_each(|stuck| taken.stuck_with(stuck.items, stuck.off));
            }
            Err(off) => taken.stuck_with(order_keys, off),
        }
        taken
    }
}

#[cfg(test)]
#[path = "ways_in_test.rs"]
mod ways_in_test;
