//! A storage in memory for the tests, and a spool with sealed files in it. Its servers sign real receipts
//! ([`azlin_client::testkit`]). Tests only.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use azlin_client::{
    first::StorageAddress,
    testkit::Cluster,
    Named,
};
use azlin_cluster_map::names::LinkId;
use azlin_content::{pack::pack_name, PackName};
use azlin_deliver::{proof::Place, spool::Spool};
use azlin_drop::handover::{ack_file, ask_file, sealed_file};
use azlin_regbase::{DropId, ObjectName, RequestId};
use azlin_seams::SpaceId;
use azlin_wire::{
    head::Header,
    values::{ObjectLength, Setting},
    verbs::RequestUpload,
};

use super::{
    link::MailLink,
    storage::{Failure, Handed, Opener, Reach, Storage},
    up::Paths,
};
use crate::testdir::TestDir;

pub const SPACE: SpaceId = SpaceId::from_bytes([5; 16]);
pub const REQUEST: RequestId = RequestId::from_bytes([6; 16]);

pub const DOWN: Failure = Failure::new(Reach::Down, "storage-down");

/// What the storage has, what it was asked, and what goes wrong.
pub struct State {
    servers: Cluster,
    /// The files that it has, by the names of their drops.
    pub has: BTreeMap<String, PackName>,
    /// The drops that it was asked about, in this order.
    pub asked: Vec<String>,
    /// The key files with which it was opened.
    pub keys: Vec<PathBuf>,
    /// The servers that sign. The map asks for two of the three.
    pub signs: Vec<u32>,
    /// It cannot be opened.
    pub shut: Option<Failure>,
    /// Every question fails like this.
    pub fails: Option<Failure>,
    /// Every question gets this answer.
    pub answers: Option<Handed>,
    /// It takes the next file, and the answer gets lost.
    pub loses_the_answer: bool,
}

/// The storage. A clone of it is the same one.
#[derive(Clone)]
pub struct InMemory(Arc<Mutex<State>>);

impl Default for InMemory {
    fn default() -> InMemory {
        InMemory(Arc::new(Mutex::new(State {
            servers: Cluster::of(3, 2),
            has: BTreeMap::new(),
            asked: Vec::new(),
            keys: Vec::new(),
            signs: vec![1, 2],
            shut: None,
            fails: None,
            answers: None,
            loses_the_answer: false,
        })))
    }
}

impl InMemory {
    pub fn with<T>(&self, look: impl FnOnce(&mut State) -> T) -> T {
        look(&mut self.0.lock().unwrap())
    }

    /// The text of `drive.json` for this storage.
    pub fn link(&self, key: &Path) -> serde_json::Value {
        let anchors = self.with(|s| s.servers.anchors());
        let server = "203.0.113.7:12611".parse().unwrap();
        let address = StorageAddress::new(server, LinkId::from_bytes([7; 48]), anchors.root).unwrap();
        serde_json::json!({
            "version": 2,
            "storage": address.to_string(),
            "cluster": anchors.cluster.unwrap(),
            "space": SPACE.to_string(),
            "key": key.to_str().unwrap(),
        })
    }

    /// Where the sealing side sends its mails.
    pub fn place(&self) -> Place {
        Place {
            anchors: self.with(|s| s.servers.anchors()),
            space: SPACE,
            request: REQUEST,
        }
    }
}

impl Opener for InMemory {
    fn open(&self, link: &MailLink, _state: &Path) -> Result<Box<dyn Storage>, Failure> {
        self.with(|s| {
            s.keys.push(link.key.clone());
            s.shut.map_or(Ok(()), Err)
        })?;
        assert_eq!(link.space, SPACE);
        Ok(Box::new(self.clone()))
    }
}

impl Storage for InMemory {
    fn greet(&self) -> Result<(), Failure> {
        self.with(|s| s.fails.map_or(Ok(()), Err))
    }

    fn hand_over(&self, ask: &RequestUpload, sealed: Vec<u8>) -> Result<Handed, Failure> {
        self.with(|s| {
            let name = ask.drop.to_string();
            s.asked.push(name.clone());
            if let Some(failure) = s.fails {
                return Err(failure);
            }
            if let Some(answer) = &s.answers {
                return Ok(answer.clone());
            }
            assert_eq!((ask.request, ask.length.get(), ask.hash), (REQUEST, sealed.len() as u64, pack_name(&sealed)));
            if let Setting::Is(first) = ask.first {
                if !s.has.contains_key(&first.to_string()) {
                    return Ok(Handed::NoFirst);
                }
            }
            if *s.has.entry(name).or_insert(ask.hash) != ask.hash {
                return Ok(Handed::IdTaken);
            }
            if std::mem::take(&mut s.loses_the_answer) {
                return Err(DOWN);
            }
            if s.signs.len() < 2 {
                return Ok(Handed::TooFew);
            }
            let object = Named {
                name: ObjectName::Drop {
                    request: REQUEST,
                    drop: ask.drop,
                },
                hash: ask.hash,
            };
            Ok(Handed::Stored {
                paper: s.servers.paper(SPACE, &object, &s.signs),
            })
        })
    }
}

/// The folders of a server for one test.
pub struct Server {
    pub dir: TestDir,
    pub paths: Paths,
    pub storage: InMemory,
}

/// Whether a sealed file is a piece of a mail behind its first one.
#[derive(Clone, Copy)]
pub enum Piece<'a> {
    First,
    Behind(&'a str),
}

impl Server {
    pub fn new(test: &str) -> Server {
        let dir = TestDir::new(test);
        let paths = Paths {
            link: dir.join("drive.json"),
            spool: dir.join("spool"),
            state: dir.join("state"),
        };
        let storage = InMemory::default();
        fs::write(&paths.link, storage.link(&dir.join("key")).to_string()).unwrap();
        fs::create_dir_all(&paths.spool).unwrap();
        Server { dir, paths, storage }
    }

    pub fn spool(&self) -> Spool {
        Spool::open(&self.paths.spool).unwrap()
    }

    /// Puts a file into the spool as the sealing side does, with its question.
    pub fn piece(&self, n: u8, bytes: &[u8], piece: Piece<'_>) -> String {
        let drop = DropId::from_bytes([n; 16]);
        let ask = RequestUpload {
            request: REQUEST,
            drop,
            length: ObjectLength::new(bytes.len() as u64).unwrap(),
            hash: pack_name(bytes),
            sender: Setting::Unset,
            first: match piece {
                Piece::First => Setting::Unset,
                Piece::Behind(first) => Setting::Is(first.parse().unwrap()),
            },
        };
        self.spool().write_sealed(&drop.to_string(), &ask.encode().unwrap(), bytes).unwrap();
        drop.to_string()
    }

    /// A mail of one piece.
    pub fn mail(&self, n: u8, bytes: &[u8]) -> String {
        self.piece(n, bytes, Piece::First)
    }

    pub fn has_ack(&self, name: &str) -> bool {
        self.paths.spool.join(ack_file(name)).exists()
    }

    pub fn file(&self, name: &str) -> PathBuf {
        self.paths.spool.join(sealed_file(name))
    }

    pub fn ask(&self, name: &str) -> PathBuf {
        self.paths.spool.join(ask_file(name))
    }
}

/// Bytes that are no two times the same for different lengths.
pub fn bytes(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i * 31 + len) as u8).collect()
}
