//! A storage for the tests: three servers in one datacenter, and two of them have to sign before something counts as stored.
//! Its maps are real ones with real signatures. Its receipts are made up: who signs is a number, because the check of the
//! signatures is the client's and has its own tests. Tests only.

use std::collections::{BTreeMap, BTreeSet};

use azlin_client::{Anchors, TooFewReceipts};
use azlin_cluster_map::{
    fixture::{even, grid, map_key, root, vouched, CLUSTER},
    map::Rule,
    open::{open as open_map, Seen, SignedMap},
};
use azlin_content::{pack::pack_name, PackName};
use azlin_regbase::{new_key_suite, verify_sender, DropId, RequestId, SealPublic, Sent, SignatureSet, SignerPublic};
use azlin_requests::{open, Joined, Joining, Mail, Opened, What};
use azlin_seams::SpaceId;
use azlin_wire::{head::Header, values::Setting, verbs::RequestUpload};
use azul_crypto::{
    kem::{kem_keygen_from_seed, KemSecret},
    Policy,
};
use serde::{Deserialize, Serialize};

use crate::{
    dropfile::Dropped,
    proof::{Held, NotProved, Papers, Place},
    spool::Spool,
};

/// The servers of the storage.
pub const ALL: [u32; 3] = [1, 2, 3];

/// What a server says that it holds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Receipt {
    pub server: u32,
    pub space: String,
    pub request: String,
    pub drop: String,
    pub hash: String,
}

#[derive(Serialize, Deserialize)]
struct Paper {
    map: String,
    receipts: Vec<Receipt>,
}

/// The storage, as one space of it with a request for mail.
pub struct Storage {
    pub dropped: Dropped,
    secret: KemSecret,
    /// The map that it hands out now.
    pub map: Vec<u8>,
}

/// Map `epoch` of the storage. Two maps with one number and another `made_at` are two different ones.
pub fn map(epoch: u64, made_at: i64) -> Vec<u8> {
    let mut map = grid(1, 3, 1, Rule::THREE_SERVERS, even);
    map.epoch = epoch;
    map.created_at = made_at;
    map.receipts_needed = map.receipts_by_rule();
    assert_eq!(map.receipts_needed, 2);
    let key = map_key(0);
    SignedMap::of(&key.sign(&map).unwrap(), &vouched(&key, 1)).to_bytes().unwrap()
}

impl Storage {
    /// Another space, another request and another key for each `n`.
    pub fn new(n: u8) -> Storage {
        let (public, secret) = kem_keygen_from_seed(new_key_suite(), &[n; 32]).unwrap();
        Storage {
            dropped: Dropped {
                place: Place {
                    anchors: Anchors {
                        root: root().id(),
                        cluster: Some(CLUSTER.to_string()),
                    },
                    space: SpaceId::from_bytes([n; 16]),
                    request: RequestId::from_bytes([n; 16]),
                },
                key: SealPublic::new(public.suite, public.bytes).unwrap(),
            },
            secret,
            map: map(1, 1),
        }
    }

    /// The receipt of `server` for these bytes under this name.
    pub fn receipt(&self, server: u32, drop: DropId, hash: PackName) -> Receipt {
        Receipt {
            server,
            space: self.dropped.place.space.to_string(),
            request: self.dropped.place.request.to_string(),
            drop: drop.to_string(),
            hash: hash.to_string(),
        }
    }

    /// The paper with the newest map and these receipts.
    pub fn paper_of(&self, receipts: Vec<Receipt>) -> Vec<u8> {
        serde_json::to_vec(&Paper {
            map: String::from_utf8(self.map.clone()).unwrap(),
            receipts,
        })
        .unwrap()
    }

    /// The paper in which these servers sign for these bytes under this name.
    pub fn paper(&self, drop: DropId, hash: PackName, servers: &[u32]) -> Vec<u8> {
        self.paper_of(servers.iter().map(|server| self.receipt(*server, drop, hash)).collect())
    }

    /// Takes the piece `name` of the spool in, as the storage does, and answers with the paper in which `servers` sign.
    pub fn take_in(&self, spool: &Spool, name: &str, sender: &SignerPublic, servers: &[u32]) -> Vec<u8> {
        let ask = RequestUpload::decode(&spool.read_ask(name).unwrap()).unwrap();
        let sealed = spool.read_sealed(name, u64::MAX).unwrap();
        assert_eq!(ask.request, self.dropped.place.request);
        assert_eq!(ask.drop.to_string(), name);
        assert_eq!((ask.length.get(), ask.hash), (sealed.len() as u64, pack_name(&sealed)));
        let sent = Sent {
            request: ask.request,
            drop: ask.drop,
            length: ask.length.get(),
            hash: ask.hash,
        };
        let Setting::Is(signatures) = &ask.sender else {
            panic!("the request takes files of one sender only, and this one is not signed");
        };
        verify_sender(&sent, sender, &SignatureSet::from_bytes(signatures.as_bytes()).unwrap()).unwrap();
        self.paper(ask.drop, ask.hash, servers)
    }

    fn open_piece(&self, spool: &Spool, name: &str) -> (RequestUpload, Opened) {
        let ask = RequestUpload::decode(&spool.read_ask(name).unwrap()).unwrap();
        let sealed = spool.read_sealed(name, u64::MAX).unwrap();
        let opened = open(&Policy::strongest(), &self.secret, (&ask.request, &ask.drop), &sealed).unwrap();
        (ask, opened)
    }

    /// The mail that the piece `name` belongs to, as a device of the space opens it: its pieces are among `names`.
    pub fn read_mail(&self, spool: &Spool, names: &[String], name: &str) -> (Mail, Vec<u8>) {
        use azlin_requests::Head;
        let first_of = |ask: &RequestUpload| match ask.first {
            Setting::Unset => ask.drop,
            Setting::Is(first) => first,
        };
        let first = first_of(&self.open_piece(spool, name).0);
        let mut pieces = BTreeMap::new();
        for name in names {
            let (ask, opened) = self.open_piece(spool, name);
            if first_of(&ask) == first {
                let number = match &opened.head {
                    Head::First { .. } => 1,
                    Head::Next { number, .. } => *number,
                };
                assert!(pieces.insert(number, opened).is_none(), "two pieces with the number {number}");
            }
        }
        let mut pieces = pieces.into_values();
        let start = pieces.next().unwrap();
        let mut message = start.contents().to_vec();
        let (what, mut joined) = Joining::first(first, start.head.clone(), start.contents()).unwrap();
        for piece in pieces {
            let Joined::More(joining) = joined else {
                panic!("a piece after the last one");
            };
            message.extend_from_slice(piece.contents());
            joined = joining.piece(&piece.head, piece.contents()).unwrap();
        }
        assert!(matches!(joined, Joined::Whole), "a piece is missing");
        let What::Mail(mail) = what else {
            panic!("no mail: {what:?}");
        };
        (mail, message)
    }
}

/// The check of the papers of [`Storage`].
#[derive(Clone, Copy, Debug)]
pub struct Receipts;

impl Papers for Receipts {
    fn read(&self, paper: &[u8], place: &Place, seen: &Seen, (drop, hash): (DropId, PackName)) -> Result<(Held, Seen), NotProved> {
        let paper: Paper = serde_json::from_slice(paper).map_err(|_| NotProved::Unreadable)?;
        let opened = open_map(paper.map.as_bytes(), &place.anchors, seen).map_err(NotProved::Map)?;
        let servers: BTreeSet<u32> = opened.servers().iter().map(|server| server.server).collect();
        let (right, wrong): (Vec<_>, Vec<_>) = paper.receipts.into_iter().partition(|receipt| {
            receipt.space == place.space.to_string()
                && receipt.request == place.request.to_string()
                && receipt.drop == drop.to_string()
                && receipt.hash == hash.to_string()
        });
        let signed: BTreeSet<u32> = right.iter().map(|receipt| receipt.server).filter(|server| servers.contains(server)).collect();
        if signed.len() >= usize::from(opened.map.receipts_needed) {
            Ok((Held::of_a_test(drop, hash), opened.seen()))
        } else if signed.is_empty() && !wrong.is_empty() {
            Err(NotProved::OtherObject)
        } else {
            Err(NotProved::TooFew(TooFewReceipts))
        }
    }
}
