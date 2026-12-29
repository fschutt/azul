//! How many connections the door has, and how many of them have not said who they are.
//!
//! A stranger costs a key exchange, a signature and memory, and all the node knows of him is an address.
//! The address on a packet can be anybody's until something that was sent there has come back. So there
//! are two counts for each address: those who only wrote it on a packet, and those who have shown that it
//! is theirs. Without the second one, somebody could fill the places of another one's address from
//! outside and keep him out.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::Limits;

/// Whether a caller has shown that he gets what is sent to his address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Address {
    /// It stands on his packet.
    Written,
    /// He sent back what only that address got.
    Shown,
}

/// What the door says to somebody who comes.
#[derive(Debug)]
pub(super) enum Entry {
    Come(Place),
    /// He is asked to show his address first, and may come again with it.
    ShowAddress,
    /// All places are taken. The client goes to another node.
    Full(Full),
}

/// Which places are taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Full {
    Connections,
    Strangers,
    ThisAddress,
}

#[derive(Debug)]
pub(super) struct Places {
    connections: usize,
    strangers: usize,
    of_one_address: usize,
    on_trust: usize,
    on_trust_of_one_address: usize,
    taken: Mutex<Taken>,
}

#[derive(Debug, Default)]
struct Taken {
    connections: usize,
    strangers: usize,
    /// An address without strangers has no entry, so the table stays as short as their number.
    by_address: HashMap<IpAddr, Strangers>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Strangers {
    written: usize,
    shown: usize,
}

impl Strangers {
    fn of(&mut self, address: Address) -> &mut usize {
        match address {
            Address::Written => &mut self.written,
            Address::Shown => &mut self.shown,
        }
    }
}

/// The place of one connection. Free again when it is dropped.
#[derive(Debug)]
pub(super) struct Place {
    places: Arc<Places>,
    stranger: Option<(IpAddr, Address)>,
}

/// Whom an address counts for: an IPv6 client by its first half, since whoever has one address there has
/// all of them; an IPv4 address in the clothes of IPv6 as what it is.
fn counted(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        IpAddr::V4(four) => IpAddr::V4(four),
        IpAddr::V6(six) => {
            let [a, b, c, d, ..] = six.segments();
            IpAddr::V6(Ipv6Addr::new(a, b, c, d, 0, 0, 0, 0))
        }
    }
}

impl Places {
    pub(super) fn new(limits: &Limits) -> Arc<Places> {
        Arc::new(Places {
            connections: limits.connections,
            strangers: limits.strangers,
            of_one_address: limits.strangers_of_one_address,
            on_trust: limits.strangers_on_trust,
            on_trust_of_one_address: limits.strangers_on_trust_of_one_address,
            taken: Mutex::default(),
        })
    }

    fn taken(&self) -> MutexGuard<'_, Taken> {
        self.taken.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Asks for a place for somebody at `from`.
    pub(super) fn enter(self: &Arc<Self>, from: IpAddr, address: Address) -> Entry {
        let from = counted(from);
        let mut taken = self.taken();
        if taken.connections >= self.connections {
            return Entry::Full(Full::Connections);
        }
        if taken.strangers >= self.strangers {
            return Entry::Full(Full::Strangers);
        }
        let own = taken.by_address.get(&from).copied().unwrap_or_default();
        match address {
            Address::Written => {
                if taken.strangers >= self.on_trust || own.written >= self.on_trust_of_one_address {
                    return Entry::ShowAddress;
                }
            }
            Address::Shown => {
                if own.shown >= self.of_one_address {
                    return Entry::Full(Full::ThisAddress);
                }
            }
        }
        taken.connections += 1;
        taken.strangers += 1;
        *taken.by_address.entry(from).or_default().of(address) += 1;
        Entry::Come(Place {
            places: Arc::clone(self),
            stranger: Some((from, address)),
        })
    }

    /// Open connections now, and the strangers among them.
    pub(super) fn count(&self) -> (usize, usize) {
        let taken = self.taken();
        (taken.connections, taken.strangers)
    }
}

impl Place {
    /// The connection has said who it is: its place among the strangers is free.
    pub(super) fn known(&mut self) {
        let Some((from, address)) = self.stranger.take() else {
            return;
        };
        let mut taken = self.places.taken();
        taken.strangers = taken.strangers.saturating_sub(1);
        if let Some(own) = taken.by_address.get_mut(&from) {
            let count = own.of(address);
            *count = count.saturating_sub(1);
            if *own == Strangers::default() {
                taken.by_address.remove(&from);
            }
        }
    }

    pub(super) const fn is_stranger(&self) -> bool {
        self.stranger.is_some()
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        self.known();
        let mut taken = self.places.taken();
        taken.connections = taken.connections.saturating_sub(1);
    }
}

#[cfg(test)]
#[path = "places_test.rs"]
mod tests;
