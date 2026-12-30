//! When a pack is safe.
//!
//! "It is saved" is the word of one server. Its disk can be full, or somebody else can have taken it
//! over. So each server that holds parts of a pack signs that it does, and [`Stored`] is made only when
//! enough different servers have signed. Whatever gives up a copy on this device takes a [`Stored`].
//!
//! A receipt has the key of its server beside the signature. The key counts when the signed map has a
//! server with this key, because the map names a server by the digest of its keys. So this device believes
//! no list of keys that a server sends.

use std::{collections::BTreeMap, fmt};

use azlin_cluster_map::{
    map::ClusterMap,
    open::{open, Anchors, Refused as NoMap, Seen},
};
use azlin_content::PackName;
use azlin_regbase::{document_verifier, signing_input, SignatureSet, SignerPublic};
use azlin_seams::SpaceId;
use azlin_wire::{
    body::Body,
    head::Header,
    ids::{Named, ObjectName},
    limits::MAP_MOST,
    verbs::{MayLose, PackReceipt, PackReceipts, Pieces, PACK_RECEIPT_V1},
};
use azul_crypto::sig::VerifyKeys;

use crate::node::{id_of, NodeId};

/// A pack of which enough servers have signed that they hold their parts. How many are enough stands in
/// the signed map of the storage. With one server it is one.
///
/// Only with it a program frees the space of a file, or deletes the pack that this one replaces, or
/// deletes a mail at the old provider. For a file it needs besides that its entry is in the storage
/// ([`Base::entry`](crate::Base::entry)).
///
/// ```compile_fail,E0451
/// // Nobody writes it by hand.
/// use azlin_client::{Named, Stored};
/// fn by_hand(space: azlin_seams::SpaceId, object: Named) -> Stored {
///     Stored { space, object }
/// }
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stored {
    space: SpaceId,
    object: Named,
}

impl Stored {
    #[must_use]
    pub const fn space(&self) -> SpaceId {
        self.space
    }

    /// The name of the object: a pack, a file of the repository, or a drop.
    #[must_use]
    pub const fn name(&self) -> &ObjectName {
        &self.object.name
    }

    /// The hash of its bytes, which the servers have signed.
    #[must_use]
    pub const fn hash(&self) -> PackName {
        self.object.hash
    }

    /// Checks the proof that somebody else got for an object, for example the server of a mail address
    /// that has put a mail into this space. `object` is what he says that it is about.
    ///
    /// It asks nobody and looks at no clock. `seen` is the newest map that the caller knew before, and what
    /// comes back beside the proof is the one to keep from now on.
    ///
    /// # Errors
    ///
    /// The object is not known to be stored. The caller keeps what he has.
    pub fn from_paper(
        paper: &[u8],
        anchors: &Anchors,
        seen: &Seen,
        space: SpaceId,
        object: &Named,
    ) -> Result<(Stored, Seen), NotProved> {
        let (map, receipts) = parts_of(paper).ok_or(NotProved::Unreadable)?;
        let receipts = PackReceipts::read(receipts).map_err(|_| NotProved::Unreadable)?;
        let opened = open(map, anchors, seen).map_err(NotProved::Map)?;
        let receipts = receipts.receipts.as_slice();
        if receipts.iter().any(|one| !is_about(one, space, object)) {
            return Err(NotProved::OtherObject);
        }
        let (stored, _) =
            judge(&Holders::of(&opened.map), space, object, receipts).map_err(NotProved::TooFew)?;
        Ok((stored, opened.seen()))
    }
}

/// The most bytes of a proof for [`Stored::from_paper`]. A reader stops there.
pub const PAPER_MOST: u64 = 5 + MAP_MOST + PackReceipts::MOST;

/// The number of this form of the proof, its first byte.
const PAPER_FORM: u8 = 1;

/// The proof that somebody else can check: the signed map as it came, and the receipts. In front the number
/// of this form and the length of the map.
pub(crate) fn paper_of(map: &[u8], receipts: &PackReceipts) -> Option<Vec<u8>> {
    let length = u32::try_from(map.len()).ok()?;
    let receipts = receipts.write().ok()?;
    Some([&[PAPER_FORM], &length.to_be_bytes()[..], map, &receipts[..]].concat())
}

/// The signed map and the bytes of the receipts.
fn parts_of(paper: &[u8]) -> Option<(&[u8], &[u8])> {
    if paper.len() as u64 > PAPER_MOST {
        return None;
    }
    let (form, rest) = paper.split_first()?;
    let (length, rest) = rest.split_first_chunk::<4>()?;
    let length = usize::try_from(u32::from_be_bytes(*length)).ok()?;
    (*form == PAPER_FORM)
        .then(|| rest.split_at_checked(length))
        .flatten()
}

/// Why a proof is none.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotProved {
    #[error("the proof that it is stored cannot be read")]
    Unreadable,
    #[error("the list of the storage servers in the proof: {0}")]
    Map(NoMap),
    #[error(transparent)]
    TooFew(TooFewReceipts),
    /// A receipt in it is about another object, or about other bytes under this name.
    #[error("the proof is about something else")]
    OtherObject,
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

/// The receipt of one server for its parts of one object. Its signature, the server and the object were
/// checked before.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Receipt {
    node: NodeId,
    /// The numbers of its parts. Another server can have the same one.
    parts: Vec<u64>,
}

/// What a map asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Enough {
    /// How many different servers have to sign.
    servers: u8,
    /// How many different parts bring the data back.
    parts: u8,
}

/// What the signed map says about receipts: who can sign one, and what is enough.
#[derive(Clone, Debug)]
pub(crate) struct Holders {
    servers: Vec<NodeId>,
    enough: Enough,
}

impl Holders {
    pub(crate) fn of(map: &ClusterMap) -> Holders {
        Holders {
            servers: map
                .members()
                .filter_map(|server| id_of(&server.link))
                .collect(),
            enough: Enough {
                servers: map.receipts_needed,
                parts: map.classes.standard().k,
            },
        }
    }
}

/// Whether enough servers have signed that they hold this object. It checks signatures, so it runs on a
/// thread that may take its time. A receipt that does not count is left out: a server that sends one among
/// four good ones does not take the word of the four away.
pub(crate) fn judge(
    holders: &Holders,
    space: SpaceId,
    object: &Named,
    receipts: &[PackReceipt],
) -> Result<(Stored, MayLose), TooFewReceipts> {
    let good = receipts.iter().filter(|one| is_about(one, space, object));
    let good = good
        .filter_map(|one| Some((one.text.map, signed(holders, one)?)))
        .collect::<Vec<_>>();
    // The number of a part says which piece it is within one map only. Example: server 2 has signed "part 3" by map 7, and server 4
    // "part 3" by map 8, and these are two pieces. So the receipts of each map are counted for themselves.
    let by_each_map = good.iter().map(|(map, _)| {
        let same = good.iter().filter(|(other, _)| other == map);
        let same = same.map(|(_, one)| one.clone()).collect::<Vec<_>>();
        weigh(&same, holders.enough)
    });
    let may_lose = by_each_map.flatten().max().ok_or(TooFewReceipts)?;
    let object = object.clone();
    Ok((Stored { space, object }, may_lose))
}

fn is_about(receipt: &PackReceipt, space: SpaceId, object: &Named) -> bool {
    let text = &receipt.text;
    text.space == space && text.name == object.name && text.hash == object.hash
}

/// The receipt, when a server of the map has signed it. The map names a server by the digest of its keys, so
/// the key that comes with the receipt is that of the server or it does not fit.
fn signed(holders: &Holders, receipt: &PackReceipt) -> Option<Receipt> {
    let text = &receipt.text;
    let node = id_of(&text.node).filter(|node| holders.servers.contains(node))?;
    let public = SignerPublic::from_bytes(receipt.public.as_bytes()).ok()?;
    if public.suite() != azlin_mesh::SUITE {
        return None;
    }
    let keys = VerifyKeys::from_bytes(azlin_mesh::SUITE, public.keys()).ok()?;
    if NodeId::of(&keys) != node {
        return None;
    }
    let bytes = signing_input(&PACK_RECEIPT_V1, &text.encode().ok()?);
    let signatures = SignatureSet::from_bytes(receipt.signatures.as_bytes()).ok()?;
    public
        .check(&document_verifier(), &bytes, &signatures)
        .ok()?;
    let parts = text.parts.as_slice().iter().map(|part| part.get());
    Some(Receipt {
        node,
        parts: parts.collect(),
    })
}

/// Counts different servers and different parts, never receipts: a server that sends its receipt five
/// times has signed once, and a part that lies on two servers is one part. `None`: they are too few.
fn weigh(receipts: &[Receipt], enough: Enough) -> Option<MayLose> {
    let mut parts_of: BTreeMap<NodeId, u32> = BTreeMap::new();
    for receipt in receipts {
        let parts = parts_of.entry(receipt.node).or_default();
        for part in &receipt.parts {
            // An object has at most 32 parts. A number above that is none.
            let place = u32::try_from(*part).ok();
            *parts |= place.and_then(|place| 1u32.checked_shl(place)).unwrap_or(0);
        }
    }
    // Who holds nothing has signed nothing.
    parts_of.retain(|_, parts| *parts != 0);
    let servers: Vec<u32> = parts_of.into_values().collect();
    let bring_it_back = |lost| least_left(&servers, lost) >= u32::from(enough.parts.max(1));
    if servers.len() < usize::from(enough.servers) || !bring_it_back(0) {
        return None;
    }
    Some(
        match (bring_it_back(1), bring_it_back(2), bring_it_back(3)) {
            (true, true, true) => MayLose::ThreeServers,
            (true, true, false) => MayLose::TwoServers,
            (true, false, _) => MayLose::OneServer,
            (false, _, _) => MayLose::NoServer,
        },
    )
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
pub(crate) fn worse_of(said: Pieces, by_receipts: MayLose) -> Pieces {
    match said {
        Pieces::Home { may_lose } if by_receipts >= may_lose => Pieces::Home { may_lose },
        Pieces::Home { may_lose } | Pieces::NotHome { may_lose } => Pieces::NotHome {
            may_lose: may_lose.min(by_receipts),
        },
    }
}

#[cfg(test)]
#[path = "stored_test.rs"]
mod tests;
