//! Which pieces of an object the servers have, and the receipts with which they say so.
//!
//! "It is saved" is the word of one server, and its disk can be full, or somebody else can have taken it over. So the
//! server that took a pack asks all of them, itself among them. Each looks on its own disks and signs for what it finds
//! there. The app counts the signatures by the signed map, and only then it frees its own copy.
//!
//! ```text
//!  app ── pack_commit ──► server A ──► its own disks             "I have the parts 0 and 1", signed by A
//!                            ├──────► server B, /rpc/object/holds "I have the parts 2 and 3", signed by B
//!                            └──────► server C                    no answer, so nothing of it counts
//!  app ◄── both receipts, and "not all at home" ──┘
//! ```
//!
//! # The parts of a receipt
//!
//! A pack is cut into stripes of 4 MiB, and each stripe into 6 pieces of which any 4 bring it back. Each stripe lies in a
//! placement group of its own, so the piece 0 of one stripe is on server A and that of the next one on server B. A
//! receipt has only one list of parts for the whole pack. So the pieces of each stripe are put in one order first: by the
//! server that is their home, and by their place. The part 3 of a pack is the piece at place 3 of this order, in every
//! stripe, and a server signs for a part only when it has it of all stripes.
//!
//! In each stripe different parts are different pieces. So 4 different parts are 4 different pieces of every stripe, and
//! whoever counts parts never counts too much. He can count too little: with four servers one of them can have pieces of
//! some stripes only, and then it signs for none.

use std::sync::Arc;
use std::time::Duration;

use azlin_keys::OsEntropy;
use azlin_orders::Zeroizing;
use azlin_proto::keys::Seed;
use azlin_proto::placement::mark::MapMark;
use azlin_proto::placement::{pg_of, DiskId, Placer, ServerId, DATA_SHARDS, SHARDS};
use azlin_proto::raft::ObjectMeta;
use azlin_proto::shard::ShardKey;
use azlin_regbase::{DocumentKey, KeyFault, LeaderTime};
use azlin_wire::head::Header;
use azlin_wire::ids::NodeId;
use azlin_wire::values::{List, PublicKey, ShardPlace, Signatures};
use azlin_wire::verbs::{MayLose, PackReceipt, Pieces, ReceiptText, PACK_RECEIPT_V1};
use serde::{Deserialize, Serialize};

use super::cluster::net::Named;
use super::meta::registry::look;
use super::native::mark::Mark;
use super::native::names::{where_lies, Place};
use super::store::shard::ShardStore;
use super::{Node, NodeError};

/// How long another server may take for its look. The app waits meanwhile, and it can ask once more.
const ANSWER: Duration = Duration::from_secs(8);

/// Which object somebody asks about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub place: Place,
    pub mark: Mark,
}

/// What the servers said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stored {
    pub pieces: Pieces,
    /// One of each server that has parts of the object, in no order.
    pub receipts: Vec<PackReceipt>,
}

// ---- pieces ----

/// Some of the six pieces of a stripe, one bit for each.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Positions(u8);

impl Positions {
    const NONE: Positions = Positions(0);
    const ALL: Positions = Positions((1 << SHARDS) - 1);

    fn with(self, position: usize) -> Positions {
        let bit = u32::try_from(position).ok();
        let bit = bit.and_then(|place| 1u8.checked_shl(place)).unwrap_or(0);
        Positions(self.0 | bit)
    }

    fn has(self, position: usize) -> bool {
        self != Positions::NONE && self.with(position) == self
    }

    /// Those in one of the two.
    const fn or(self, other: Positions) -> Positions {
        Positions(self.0 | other.0)
    }

    /// Those in both.
    const fn and(self, other: Positions) -> Positions {
        Positions(self.0 & other.0)
    }

    const fn count(self) -> usize {
        self.and(Positions::ALL).0.count_ones() as usize
    }
}

/// What one server has of one stripe.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stripe {
    /// On any of its disks.
    pub there: Positions,
    /// Those of them that lie on the disk where the map wants them.
    pub at_home: Positions,
}

/// The question to a server, at `POST /rpc/object/holds`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HoldsAsk {
    pub bucket: String,
    pub key: String,
    /// The number of the entry that made the object. No other object ever has it.
    pub version: u64,
}

/// The answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Holds {
    /// The map by which it worked out which pieces are at home, and which number each part has.
    pub map: MapMark,
    /// One for each stripe, in the order of the object.
    pub stripes: Vec<Stripe>,
    /// Its [`PackReceipt`], as that is written. `None`: there is no part that it has of all stripes.
    pub receipt: Option<Vec<u8>>,
}

/// The order in which the pieces of a stripe are numbered in a receipt: `order[3]` is the place of the part 3.
fn order(homes: &[Option<ServerId>; SHARDS]) -> [usize; SHARDS] {
    let mut order: [usize; SHARDS] = std::array::from_fn(|place| place);
    order.sort_by_key(|place| (homes.get(*place).copied().flatten(), *place));
    order
}

/// The parts of a receipt that somebody has of this stripe.
fn parts(there: Positions, homes: &[Option<ServerId>; SHARDS]) -> Positions {
    let numbered = order(homes).into_iter().enumerate();
    numbered
        .filter(|(_, place)| there.has(*place))
        .fold(Positions::NONE, |parts, (part, _)| parts.with(part))
}

/// Whether every stripe can be read from these servers, whichever `lost` of them are gone.
fn survives(servers: &[&[Stripe]], stripes: usize, lost: usize) -> bool {
    match lost {
        0 => (0..stripes).all(|stripe| {
            let of_it = servers.iter().filter_map(|server| server.get(stripe));
            let left = of_it.fold(Positions::NONE, |all, one| all.or(one.there));
            left.count() >= DATA_SHARDS
        }),
        lost if servers.len() <= lost => false,
        lost => (0..servers.len()).all(|gone| {
            let mut left = servers.to_vec();
            left.swap_remove(gone);
            survives(&left, stripes, lost.saturating_sub(1))
        }),
    }
}

/// What the answers of the servers say together about an object of so many stripes. `here` is the map of the server that
/// asked: what a server with another one calls "at home" can be another place.
fn weigh(stripes: usize, here: &MapMark, servers: &[Holds]) -> Pieces {
    let whole = servers
        .iter()
        .filter(|holds| holds.stripes.len() == stripes);
    let whole: Vec<&Holds> = whole.collect();
    let all_at_home = (0..stripes).all(|stripe| {
        let same = whole.iter().filter(|holds| holds.map == *here);
        let of_it = same.filter_map(|holds| holds.stripes.get(stripe));
        of_it.fold(Positions::NONE, |all, one| all.or(one.at_home)) == Positions::ALL
    });
    // whoever has nothing can be lost without a loss
    let with_some = whole.iter().filter(|holds| {
        let mut of_it = holds.stripes.iter();
        of_it.any(|stripe| stripe.there != Positions::NONE)
    });
    let with_some: Vec<&[Stripe]> = with_some.map(|holds| holds.stripes.as_slice()).collect();
    let may_lose = [
        (3, MayLose::ThreeServers),
        (2, MayLose::TwoServers),
        (1, MayLose::OneServer),
    ];
    let may_lose = may_lose
        .into_iter()
        .find(|(lost, _)| stripes > 0 && survives(&with_some, stripes, *lost))
        .map_or(MayLose::NoServer, |(_, may_lose)| may_lose);
    if all_at_home && stripes > 0 {
        Pieces::Home { may_lose }
    } else {
        Pieces::NotHome { may_lose }
    }
}

// ---- the signature ----

/// The keys with which this server signs its receipts: the ones that the map names for it (`Server.link`). It signs a
/// [`ReceiptText`] and nothing else, so whoever reaches it cannot have it sign the proof of a connection.
pub struct ReceiptKey(DocumentKey);

/// Why there is no receipt.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NoReceipt {
    #[error("the keys of this server: {0}")]
    Key(#[from] KeyFault),
    #[error("a receipt cannot be written: {0}")]
    Written(String),
    #[error("signing a receipt broke off: {0}")]
    BrokeOff(String),
}

impl ReceiptKey {
    /// The keys that come from the seed of this server.
    ///
    /// # Errors
    /// They are of a suite with which no document is signed.
    pub fn of(seed: &Seed) -> Result<ReceiptKey, KeyFault> {
        let seeds = seed.mesh_keys().to_bytes();
        let suite = azlin_mesh::SUITE.0.to_be_bytes();
        // its whole room at once: a buffer that grows leaves a copy of the seeds behind
        let mut secret =
            Zeroizing::new(Vec::with_capacity(suite.len().saturating_add(seeds.len())));
        secret.extend_from_slice(&suite);
        secret.extend_from_slice(&seeds);
        DocumentKey::from_secret(&secret).map(ReceiptKey)
    }

    /// Signs what this server says about its own disks.
    ///
    /// # Errors
    /// See [`NoReceipt`].
    pub fn sign(&self, text: ReceiptText) -> Result<PackReceipt, NoReceipt> {
        let written = |why: &dyn std::fmt::Display| NoReceipt::Written(why.to_string());
        let bytes = text.encode().map_err(|why| written(&why))?;
        let signed = self.0.sign(&PACK_RECEIPT_V1, &bytes, &mut OsEntropy)?;
        let signatures = Signatures::new(signed.as_bytes().to_vec());
        let public = PublicKey::new(self.0.public().to_bytes());
        match (signatures, public) {
            (Some(signatures), Some(public)) => Ok(PackReceipt {
                text,
                signatures,
                public,
            }),
            (None, _) | (_, None) => Err(written(&"the key or the signature is too long")),
        }
    }
}

// ---- the look of one server ----

/// Looks on the disks of this server for the pieces of an object, and signs for what is there.
///
/// It goes by its own copy of the metadata and never by what the other server says of the object. So nobody gets a
/// receipt for pieces that belong to something else.
///
/// # Errors
/// This server cannot tell now. Then nothing of it counts.
pub async fn holds_here(node: &Node, ask: &HoldsAsk) -> Result<Holds, NodeError> {
    let current = node.control.map().and_then(|map| map.current());
    let current = current.ok_or_else(|| later("this server has no map"))?;
    let disks = node.shards.get();
    let disks = disks.ok_or_else(|| later("this server serves no shard disks yet"))?;
    let object = object_here(node, ask).await?;
    let me = ServerId::try_from(node.node_id).ok();
    let placer = Placer::new(&current.map);
    let mut stripes = Vec::with_capacity(object.chunks.len());
    let mut of_all = Positions::ALL;
    for chunk in &object.chunks {
        let pg = pg_of(&chunk.id);
        let placement = placer.place(pg);
        let placement = placement.map_err(|why| NodeError::Internal(why.to_string()))?;
        let server_of = |disk: DiskId| current.map.disk(disk).map(|disk| disk.server);
        let homes = placement.disks.map(server_of);
        let mut stripe = Stripe::default();
        for (place, home) in placement.disks.into_iter().enumerate() {
            let key = ShardKey {
                pg,
                chunk: chunk.id,
                pos: u8::try_from(place).unwrap_or(u8::MAX),
            };
            let is_home = homes.get(place).copied().flatten() == me;
            if is_home && has(&disks.store, Some(home), &key).await {
                stripe.there = stripe.there.with(place);
                stripe.at_home = stripe.at_home.with(place);
            } else if has(&disks.store, None, &key).await {
                stripe.there = stripe.there.with(place);
            }
        }
        of_all = of_all.and(parts(stripe.there, &homes));
        stripes.push(stripe);
    }
    let of_all = if stripes.is_empty() {
        Positions::NONE
    } else {
        of_all
    };
    let map = current.signed.mark;
    let receipt = match receipt(node, ask, &object, map, of_all).await {
        Ok(receipt) => receipt,
        Err(why) => {
            log::error!(target: "azlin::native", "this server has pieces of an object and cannot sign for them: {why}");
            None
        }
    };
    Ok(Holds {
        map,
        stripes,
        receipt,
    })
}

fn later(why: &str) -> NodeError {
    NodeError::Unavailable(why.to_string())
}

/// The object in this server's own copy of the metadata. It was made a moment ago, so this server may have to read on
/// first.
async fn object_here(node: &Node, ask: &HoldsAsk) -> Result<ObjectMeta, NodeError> {
    if let Some(object) = row_here(node, ask).await? {
        return Ok(object);
    }
    look::catch_up(node).await?;
    let object = row_here(node, ask).await?;
    object.ok_or_else(|| later("this server knows no such object"))
}

async fn row_here(node: &Node, ask: &HoldsAsk) -> Result<Option<ObjectMeta>, NodeError> {
    let (bucket, key) = (ask.bucket.clone(), ask.key.clone());
    let row = node.sm.read(move |db| db.object(&bucket, &key, false));
    let row = row
        .await
        .map_err(|why| NodeError::Internal(why.to_string()))?;
    Ok(row.filter(|row| row.version == ask.version))
}

/// Whether a disk has a piece. A disk that does not say so has not said that it has it.
async fn has(disks: &ShardStore, disk: Option<DiskId>, key: &ShardKey) -> bool {
    match disks.has(disk, key).await {
        Ok(found) => found.is_some(),
        Err(why) => {
            log::warn!(target: "azlin::native", "a disk of this server does not say whether it has a piece: {why}");
            false
        }
    }
}

/// The receipt of this server for the parts that it has of all stripes, as it goes over the line.
async fn receipt(
    node: &Node,
    ask: &HoldsAsk,
    object: &ObjectMeta,
    map: MapMark,
    parts: Positions,
) -> Result<Option<Vec<u8>>, NoReceipt> {
    let parts = (0..SHARDS).filter(|part| parts.has(*part));
    let parts = parts.filter_map(|part| ShardPlace::new(part as u64));
    // a list has at least one
    let Some(parts) = List::new(parts.collect()) else {
        return Ok(None);
    };
    let other_door = || NoReceipt::Written("this protocol did not write the object".to_string());
    let lies = where_lies(&ask.bucket, &ask.key).ok_or_else(other_door)?;
    let mark = Mark::parse(&object.etag).ok_or_else(other_door)?;
    let text = ReceiptText {
        node: NodeId::from_bytes(*node.net.me().id().bytes()),
        space: lies.space,
        name: lies.name,
        hash: mark.hash,
        parts,
        map,
        time: LeaderTime::from_secs(u64::try_from(crate::util::now()).unwrap_or(0)),
    };
    let key = Arc::clone(node.net.receipts());
    // a signature with ML-DSA-87 is too long for a thread that serves connections
    let signed = tokio::task::spawn_blocking(move || key.sign(text)).await;
    let signed = signed.map_err(|broken| NoReceipt::BrokeOff(broken.to_string()))??;
    let written = signed.encode();
    written
        .map(Some)
        .map_err(|why| NoReceipt::Written(why.to_string()))
}

// ---- all servers ----

/// Asks all servers of the map what they have of an object.
///
/// # Errors
/// The metadata group does not answer, or it has no such object now. A server that does not answer is no error: nothing
/// of it counts.
pub async fn ask(node: &Node, wanted: &Wanted) -> Result<Stored, NodeError> {
    let current = node.control.map().and_then(|map| map.current());
    let current = current.ok_or_else(|| later("this server has no map"))?;
    let (bucket, key) = (wanted.place.bucket().as_str(), wanted.place.key());
    let row = node.meta_get(bucket, key, false).await?;
    let row = row.filter(|row| row.etag == wanted.mark.to_string());
    let row = row.ok_or_else(|| later("the object went away meanwhile"))?;
    let question = HoldsAsk {
        bucket: bucket.to_string(),
        key: key.to_string(),
        version: row.version,
    };
    let servers = current.map.members().map(|server| u64::from(server.id));
    let answers = servers.map(|server| one(node, server, &question));
    let answers = futures::future::join_all(answers).await;
    let answers: Vec<(NodeId, Holds)> = answers.into_iter().flatten().collect();
    let here = current.signed.mark;
    let receipts = answers.iter().filter(|(_, holds)| holds.map == here);
    let receipts = receipts.filter_map(|(server, holds)| receipt_of(server, holds));
    let receipts = receipts.collect();
    let holds: Vec<Holds> = answers.into_iter().map(|(_, holds)| holds).collect();
    Ok(Stored {
        pieces: weigh(row.chunks.len(), &here, &holds),
        receipts,
    })
}

/// What one server says, and its id. `None`: nothing of it counts.
async fn one(node: &Node, server: u64, question: &HoldsAsk) -> Option<(NodeId, Holds)> {
    let (id, holds) = if server == node.node_id {
        let holds = holds_here(node, question).await;
        (*node.net.me().id(), holds.map_err(|why| why.to_string()))
    } else {
        let Named::Is(id) = node.net.nodes().id_of(server) else {
            log::info!(target: "azlin::native", "nobody knows the id of server {server}, so nothing of it counts");
            return None;
        };
        let holds = node.cluster.holds(server, question, ANSWER).await;
        (id, holds.map_err(|why| why.to_string()))
    };
    match holds {
        Ok(holds) => Some((NodeId::from_bytes(*id.bytes()), holds)),
        Err(why) => {
            log::info!(target: "azlin::native", "server {server} does not say which pieces of an object it has: {why}");
            None
        }
    }
}

/// The receipt that came with an answer, when it is one of this very server. With one in the name of another server it
/// could push the good one of that server out of the list. Whether the signature holds is checked by the app.
fn receipt_of(server: &NodeId, holds: &Holds) -> Option<PackReceipt> {
    let receipt = PackReceipt::decode(holds.receipt.as_deref()?);
    match receipt {
        Ok(receipt) if receipt.text.node == *server => Some(receipt),
        Ok(_) | Err(_) => {
            log::error!(target: "azlin::native", "a server sent a receipt that does not read or that names another server");
            None
        }
    }
}

#[cfg(test)]
#[path = "stored_test.rs"]
mod tests;
