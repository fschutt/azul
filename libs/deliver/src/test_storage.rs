//! A storage for the tests: three servers with keys, and two of them have to sign before something counts as stored. Its maps and its
//! receipts are signed as those of a real one ([`Cluster`]). Tests only.

use std::collections::BTreeMap;

use azlin_client::{testkit::Cluster, Named};
use azlin_content::{pack::pack_name, PackName};
use azlin_regbase::{new_key_suite, verify_sender, DropId, RequestId, SealPublic, Sent, SignatureSet, SignerPublic};
use azlin_requests::{open, FileState, Head, Joining, Mail, Opened, What};
use azlin_seams::SpaceId;
use azlin_wire::{head::Header, values::Setting, verbs::RequestUpload};
use azul_crypto::{
    kem::{kem_keygen_from_seed, KemSecret},
    Policy,
};

use crate::{dropfile::Dropped, proof::Place, spool::Spool};

/// The servers of the storage.
pub const ALL: [u32; 3] = [1, 2, 3];

/// The storage, as one space of it with a request for mail.
pub struct Storage {
    pub dropped: Dropped,
    secret: KemSecret,
    pub servers: Cluster,
}

impl Storage {
    /// Another space, another request and another key for each `n`.
    pub fn new(n: u8) -> Storage {
        let (public, secret) = kem_keygen_from_seed(new_key_suite(), &[n; 32]).unwrap();
        let servers = Cluster::of(3, 2);
        Storage {
            dropped: Dropped {
                place: Place {
                    anchors: servers.anchors(),
                    space: SpaceId::from_bytes([n; 16]),
                    request: RequestId::from_bytes([n; 16]),
                },
                key: SealPublic::new(public.suite, public.bytes).unwrap(),
            },
            secret,
            servers,
        }
    }

    /// The paper in which these servers sign for these bytes under this name.
    pub fn paper(&self, drop: DropId, hash: PackName, servers: &[u32]) -> Vec<u8> {
        let Place { space, .. } = self.dropped.place;
        let object = Named {
            name: self.dropped.place.object(drop),
            hash,
        };
        self.servers.paper(space, &object, servers)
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
        let Head::First { what, .. } = start.head.clone() else {
            panic!("the first piece is not there");
        };
        let mut joining = Joining::begin(first, &start.head, start.contents()).unwrap();
        for piece in pieces {
            let at = joining.piece(&piece.head, piece.contents()).unwrap();
            assert_eq!(at, message.len() as u64, "a piece at another place");
            message.extend_from_slice(piece.contents());
        }
        assert_eq!(joining.state(), FileState::Whole, "a piece is missing");
        let What::Mail(mail) = what else {
            panic!("no mail: {what:?}");
        };
        (mail, message)
    }
}
