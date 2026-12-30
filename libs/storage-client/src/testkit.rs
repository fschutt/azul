//! A storage made up for tests: its servers with a key each, its signed map, and papers with receipts that they have really signed.
//!
//! It is for the tests of programs that go by a [`Stored`](crate::Stored), such as the one that deletes a mail at the old provider.
//! It checks nothing itself: a test hands its papers to [`Stored::from_paper`](crate::Stored::from_paper), as the program does. Every
//! key comes from the number of its server, so nothing here protects anything. No program turns the feature `testkit` on.
//!
//! ```
//! # use azlin_client::{testkit::Cluster, Stored};
//! # use azlin_cluster_map::open::Seen;
//! # use azlin_content::pack::pack_name;
//! # use azlin_regbase::{DropId, ObjectName, RequestId};
//! # use azlin_seams::SpaceId;
//! # use azlin_wire::ids::Named;
//! // three servers, and two of them have to sign
//! let storage = Cluster::of(3, 2);
//! let space = SpaceId::from_bytes([1; 16]);
//! let mail = Named {
//!     name: ObjectName::Drop { request: RequestId::from_bytes([2; 16]), drop: DropId::from_bytes([3; 16]) },
//!     hash: pack_name(b"a sealed mail"),
//! };
//! let read = |signed_by| Stored::from_paper(&storage.paper(space, &mail, signed_by), &storage.anchors(), &Seen::Never, space, &mail);
//! assert!(read(&[1]).is_err());
//! assert!(read(&[1, 3]).is_ok());
//! ```

use std::{collections::BTreeMap, sync::Arc};

use azlin_cluster_map::{
    fixture,
    map::{ClusterMap, Rule},
    mark::MapMark,
    names::LinkId,
    open::{Anchors, SignedMap},
};
use azlin_mesh::Id;
use azlin_regbase::{DocumentKey, LeaderTime};
use azlin_seams::{hash48, Entropy, EntropyError, SpaceId};
use azlin_wire::{
    head::Header,
    ids::{Named, NodeId},
    values::{List, PublicKey, ShardPlace, Signatures},
    verbs::{PackReceipt, PackReceipts, ReceiptText, PACK_RECEIPT_V1},
};
use azul_crypto::sig::VerifyKeys;

use crate::stored::paper_of;

/// When the receipts here are signed, in seconds since 1970.
const SIGNED_AT: u64 = 1_800_000_000;

/// Bytes that look random and are the same in every run: a hash of the label and a counter.
struct Same {
    label: String,
    next: u64,
}

impl Same {
    fn of(label: String) -> Same {
        Same { label, next: 0 }
    }
}

impl Entropy for Same {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        for piece in out.chunks_mut(48) {
            let block = hash48("azlin-client testkit", &[self.label.as_bytes(), &self.next.to_be_bytes()]);
            piece.copy_from_slice(&block.as_bytes()[..piece.len()]);
            self.next += 1;
        }
        Ok(())
    }
}

/// The key of server `number`, also of one that is in no map.
fn key_of(number: u32) -> DocumentKey {
    DocumentKey::generate(&mut Same::of(format!("the key of server {number}"))).expect("a key")
}

fn id_of(key: &DocumentKey) -> Id {
    let public = key.public();
    Id::of(&VerifyKeys::from_bytes(public.suite(), public.keys()).expect("the public keys"))
}

/// The storage, with the map that it hands out now.
#[derive(Clone, Debug)]
pub struct Cluster {
    keys: BTreeMap<u32, Arc<DocumentKey>>,
    map: ClusterMap,
    /// The map as it is handed out, and which one it is.
    signed: (Vec<u8>, MapMark),
}

fn sign(map: &ClusterMap) -> (Vec<u8>, MapMark) {
    let key = fixture::map_key(0);
    let row = key.sign(map).expect("the map can be signed");
    let signed = SignedMap::of(&row, &fixture::vouched(&key, 1));
    (signed.to_bytes().expect("the map is not too long"), row.mark().expect("the map has a number"))
}

impl Cluster {
    /// A datacenter with `servers` servers, which are number 1, 2, 3 and so on. So many of them have to sign for an object. One server
    /// has all six parts of an object, else each server has two.
    ///
    /// # Panics
    ///
    /// No map asks for that many receipts of so few servers.
    #[must_use]
    pub fn of(servers: u32, receipts_needed: u8) -> Cluster {
        let rule = if servers == 1 { Rule::ONE_SERVER } else { Rule::THREE_SERVERS };
        let mut map = fixture::grid(1, servers, 1, rule, fixture::even);
        map.receipts_needed = receipts_needed;
        let mut keys = BTreeMap::new();
        for server in &mut map.servers {
            let key = key_of(server.id);
            server.link = LinkId::from_bytes(*id_of(&key).bytes());
            keys.insert(server.id, Arc::new(key));
        }
        let signed = sign(&map);
        Cluster { keys, map, signed }
    }

    /// What a program knows of this storage beforehand.
    #[must_use]
    pub fn anchors(&self) -> Anchors {
        Anchors {
            root: fixture::root().id(),
            cluster: Some(fixture::CLUSTER.to_string()),
        }
    }

    /// The number of the map.
    #[must_use]
    pub const fn number(&self) -> u64 {
        self.map.epoch
    }

    /// The next map. The one before it is an older one from now on, for whoever has seen this one.
    pub fn next_map(&mut self) {
        self.map = self.map.successor(self.map.created_at + 1);
        self.signed = sign(&self.map);
    }

    /// Another map with the same number. An operator makes no such map: somebody has the map key, or the map was made twice from one backup.
    pub fn another_map_with_this_number(&mut self) {
        self.map.created_at += 1;
        self.signed = sign(&self.map);
    }

    /// Server `number` is taken out of the storage, with the next map.
    pub fn take_out(&mut self, number: u32) {
        self.map.servers.retain(|server| server.id != number);
        self.map.disks.retain(|disk| disk.server != number);
        self.next_map();
    }

    /// The signed map.
    #[must_use]
    pub fn map(&self) -> &[u8] {
        &self.signed.0
    }

    /// The receipt of server `number` for this object. A server that is not in the map signs with a key of its own.
    #[must_use]
    pub fn receipt(&self, number: u32, space: SpaceId, object: &Named) -> PackReceipt {
        let key = self.keys.get(&number).cloned().unwrap_or_else(|| Arc::new(key_of(number)));
        let class = self.map.classes.standard();
        let each = class.rule.max_per_server.max(1);
        let place = u8::try_from(number.saturating_sub(1)).unwrap_or(u8::MAX);
        let first = place.saturating_mul(each) % class.pieces();
        let parts = (first..first.saturating_add(each).min(class.pieces())).map(|part| ShardPlace::new(part.into()).expect("the place of a part"));
        let text = ReceiptText {
            node: NodeId::from_bytes(*id_of(&key).bytes()),
            space,
            name: object.name.clone(),
            hash: object.hash,
            parts: List::new(parts.collect()).expect("a server has a part"),
            map: self.signed.1,
            time: LeaderTime::from_secs(SIGNED_AT),
        };
        let bytes = text.encode().expect("the text of a receipt");
        let signatures = key.sign(&PACK_RECEIPT_V1, &bytes, &mut Same::of(format!("a receipt of server {number}"))).expect("a signature");
        PackReceipt {
            text,
            signatures: Signatures::new(signatures.as_bytes().to_vec()).expect("the signatures fit"),
            public: PublicKey::new(key.public().to_bytes()).expect("the key fits"),
        }
    }

    /// The paper with the map of now and the receipts of these servers for this object. A server that is named twice signs twice, and
    /// such a paper counts for nothing.
    ///
    /// # Panics
    ///
    /// Nobody signs. There is no such paper.
    #[must_use]
    pub fn paper(&self, space: SpaceId, object: &Named, signed_by: &[u32]) -> Vec<u8> {
        self.paper_of(signed_by.iter().map(|number| self.receipt(*number, space, object)).collect())
    }

    /// The paper with the map of now and these receipts, in the order of their servers.
    ///
    /// # Panics
    ///
    /// As [`Cluster::paper`].
    #[must_use]
    pub fn paper_of(&self, mut receipts: Vec<PackReceipt>) -> Vec<u8> {
        receipts.sort_by_key(|receipt| receipt.text.node);
        let receipts = PackReceipts {
            receipts: List::new(receipts).expect("a paper has a receipt"),
        };
        paper_of(self.map(), &receipts).expect("the map and the receipts fit into a paper")
    }
}
