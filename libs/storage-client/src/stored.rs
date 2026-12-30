//! When a pack is safe.
//!
//! "It is saved" is the word of one server. Its disk can be full, or somebody else can have taken it
//! over. So each server that holds parts of a pack signs that it does, and [`Stored`] is made only when
//! enough different servers have signed. Whatever gives up a copy on this device takes a [`Stored`].

use std::{collections::BTreeMap, fmt};

use azlin_content::PackId;
use azlin_seams::SpaceId;

use crate::node::NodeId;

/// A pack of which enough servers have signed that they hold their parts. How many are enough stands in
/// the signed map of the storage. With one server it is one.
///
/// Only with it a program frees the space of a file, or deletes the pack that this one replaces, or
/// deletes a mail at the old provider. For a file it needs besides that its entry is in the storage
/// ([`Base::entry`](crate::Base::entry)).
///
/// ```compile_fail,E0451
/// // Nobody writes it by hand.
/// fn by_hand(space: azlin_seams::SpaceId, pack: azlin_content::PackId) -> azlin_client::Stored {
///     azlin_client::Stored { space, pack }
/// }
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stored {
    space: SpaceId,
    pack: PackId,
}

impl Stored {
    #[must_use]
    pub const fn space(&self) -> SpaceId {
        self.space
    }

    #[must_use]
    pub const fn pack(&self) -> PackId {
        self.pack
    }
}

/// Fewer servers have signed than the map asks for. The pack may be there all the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooFewReceipts;

impl fmt::Display for TooFewReceipts {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(
            "too few storage servers have signed that they hold it, so the copy here stays",
        )
    }
}

impl std::error::Error for TooFewReceipts {}

/// How many servers may be lost at this moment without losing the data, whichever they are.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MayLose {
    NoServer,
    OneServer,
    TwoServers,
    ThreeServers,
}

/// Where the parts of something lie after a write.
///
/// The program keeps nothing longer because of it. It can say it to a person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pieces {
    /// Each part is where the map puts it.
    Home { may_lose: MayLose },
    /// The last ones are still on their way, or a server is away and others hold its parts meanwhile.
    NotHome { may_lose: MayLose },
}

impl Pieces {
    #[must_use]
    pub const fn may_lose(self) -> MayLose {
        match self {
            Pieces::Home { may_lose } | Pieces::NotHome { may_lose } => may_lose,
        }
    }
}

/// The receipt of one server for its parts of one pack. Its signature, the server and the pack were
/// checked before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Receipt {
    pub(crate) node: NodeId,
    /// The numbers of its parts. Another server can have the same one.
    pub(crate) parts: Vec<u8>,
}

/// What a map asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Enough {
    /// How many different servers have to sign.
    pub(crate) servers: u8,
    /// How many different parts bring the data back.
    pub(crate) parts: u8,
}

/// What the receipts say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Weighed {
    Enough {
        stored: Stored,
        may_lose: MayLose,
    },
    /// The pack may be there all the same. The caller keeps his copy and asks again.
    TooFew,
}

/// Counts different servers and different parts, never receipts: a server that sends its receipt five
/// times has signed once, and a part that lies on two servers is one part.
#[allow(
    dead_code,
    reason = "the answer to a commit brings the receipts with the next form of the messages"
)]
pub(crate) fn weigh(space: SpaceId, pack: PackId, receipts: &[Receipt], enough: Enough) -> Weighed {
    let mut parts_of: BTreeMap<NodeId, u32> = BTreeMap::new();
    for receipt in receipts {
        let parts = parts_of.entry(receipt.node).or_default();
        for part in &receipt.parts {
            // A pack has at most 32 parts. A number above that is none.
            *parts |= 1u32.checked_shl(u32::from(*part)).unwrap_or(0);
        }
    }
    // Who holds nothing has signed nothing.
    parts_of.retain(|_, parts| *parts != 0);
    let servers: Vec<u32> = parts_of.into_values().collect();
    let bring_it_back = |lost| least_left(&servers, lost) >= u32::from(enough.parts.max(1));
    if servers.len() < usize::from(enough.servers) || !bring_it_back(0) {
        return Weighed::TooFew;
    }
    let may_lose = match (bring_it_back(1), bring_it_back(2), bring_it_back(3)) {
        (true, true, true) => MayLose::ThreeServers,
        (true, true, false) => MayLose::TwoServers,
        (true, false, _) => MayLose::OneServer,
        (false, _, _) => MayLose::NoServer,
    };
    Weighed::Enough {
        stored: Stored { space, pack },
        may_lose,
    }
}

/// How many different parts are left at least when so many of these servers are lost, whichever they
/// are.
fn least_left(servers: &[u32], lost: usize) -> u32 {
    let all = |left: &[u32]| left.iter().fold(0u32, |all, more| all | more).count_ones();
    if lost == 0 || servers.is_empty() {
        return all(servers);
    }
    (0..servers.len())
        .map(|gone| {
            let mut left = servers.to_vec();
            left.swap_remove(gone);
            least_left(&left, lost - 1)
        })
        .min()
        .unwrap_or(0)
}

/// What counts of the two: the word of the server that took the write, and the receipts. The one that
/// says less wins.
#[allow(
    dead_code,
    reason = "the answer to a commit brings the receipts with the next form of the messages"
)]
pub(crate) fn worse_of(said: Pieces, by_receipts: MayLose) -> Pieces {
    let may_lose = said.may_lose().min(by_receipts);
    match said {
        Pieces::Home { may_lose: most } if by_receipts >= most => Pieces::Home { may_lose },
        Pieces::Home { .. } | Pieces::NotHome { .. } => Pieces::NotHome { may_lose },
    }
}

#[cfg(test)]
#[path = "stored_test.rs"]
mod tests;
