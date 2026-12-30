//! Whether the storage holds a sealed piece of a mail for good.
//!
//! The mail is deleted at the server because of this answer, so nobody's word counts. The program that uploads has a network
//! and writes into the same folder: whoever takes it over can write any file there. What it brings is a paper with the signed
//! map of the storage and the receipts that the servers of the storage have signed. The client of the storage reads it, and
//! a piece counts only when enough different servers of that map have signed for this name and these bytes. That needs no
//! network.
//!
//! An example. The program that uploads is taken over. It throws a sealed mail away and says that it is stored. It has no
//! receipts for the hash that stands in the journal here, so the mail stays on the server.

use std::{
    fs,
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};

use azlin_client::{Anchors, NoMap, TooFewReceipts};
use azlin_cluster_map::{names::MapHash, open::Seen};
use azlin_content::PackName;
use azlin_drop::handover::sha256_hex;
use azlin_regbase::{DropId, ObjectName, RequestId};
use azlin_seams::SpaceId;
use serde::{Deserialize, Serialize};

/// The file with the newest map of the storage that this program has seen, in its state folder.
pub static MAP_FILE: &str = "map.json";
/// The most bytes of that file that are read.
const MAX_MAP_FILE: u64 = 4096;

/// Where the mails of this server go. The app writes it into `drop.json`; the program that uploads cannot change it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// Whose map of the storage counts.
    pub anchors: Anchors,
    /// The space that the mails are for.
    pub space: SpaceId,
    /// The request of this space that takes them in.
    pub request: RequestId,
}

impl Place {
    /// The name that the piece `drop` has in the storage.
    #[must_use]
    pub const fn object(&self, drop: DropId) -> ObjectName {
        ObjectName::Drop {
            request: self.request,
            drop,
        }
    }

    /// 16 digits that stand for the storage and the space. When they change, the mails of the space before are in no storage
    /// that counts. Another request of the same space changes nothing: the space has the mails.
    #[must_use]
    pub fn store(&self) -> String {
        sha256_hex(format!("{}\n{}", text_of(&self.anchors), self.space).as_bytes())[..16].to_string()
    }
}

fn text_of(anchors: &Anchors) -> String {
    format!("{}\n{}", anchors.root, anchors.cluster.as_deref().unwrap_or_default())
}

/// Enough different servers have signed that they hold the piece `drop` with the bytes of `hash`.
///
/// Only the check of a paper makes one, and only with one the journal says that a mail is stored.
///
/// ```compile_fail,E0451
/// // Nobody writes it by hand.
/// fn by_hand(drop: azlin_regbase::DropId, hash: azlin_content::PackName) -> azlin_deliver::proof::Held {
///     azlin_deliver::proof::Held { drop, hash }
/// }
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Held {
    drop: DropId,
    hash: PackName,
}

impl Held {
    #[must_use]
    pub const fn drop_id(&self) -> DropId {
        self.drop
    }

    #[must_use]
    pub const fn hash(&self) -> PackName {
        self.hash
    }

    /// For the tests of this crate, whose storage is made up.
    #[cfg(test)]
    pub(crate) const fn of_a_test(drop: DropId, hash: PackName) -> Held {
        Held { drop, hash }
    }
}

/// Why a paper does not prove that a piece is stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotProved {
    /// It is cut, or something else than a paper.
    Unreadable,
    /// Its map of the storage does not count.
    Map(NoMap),
    /// Not enough different servers have signed.
    TooFew(TooFewReceipts),
    /// They have signed for another space, another name or other bytes.
    OtherObject,
    /// This program cannot check a paper. It copies mails and deletes none.
    NoCheck,
}

/// The one check of a paper: the map, the signatures of the servers, and how many are enough.
pub trait Papers {
    /// Reads `paper` for the piece `drop` with the bytes of `hash` in `place`. `seen` is the newest map that was seen before;
    /// the answer has the one that is the newest now.
    ///
    /// # Errors
    ///
    /// [`NotProved`].
    fn read(&self, paper: &[u8], place: &Place, seen: &Seen, piece: (DropId, PackName)) -> Result<(Held, Seen), NotProved>;
}

/// The check of a program that has none: nothing is proved, so no mail is deleted.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoPapers;

impl Papers for NoPapers {
    fn read(&self, _paper: &[u8], _place: &Place, _seen: &Seen, _piece: (DropId, PackName)) -> Result<(Held, Seen), NotProved> {
        Err(NotProved::NoCheck)
    }
}

/// The newest map as the file keeps it.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Kept {
    /// Whose map it is.
    storage: String,
    epoch: u64,
    hash: MapHash,
    key_gen: u32,
}

/// Why the file with the newest map does not say which one that is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapLost {
    /// It cannot be read. Somebody could show an older map now, so no paper counts until a person has looked at it.
    Unreadable,
    /// The newest map could not be written down.
    NotWritten,
}

/// The newest map of the storage that this program has seen.
///
/// An older one is refused. It names servers that were taken out since, and the key of such a server may be in the hands of
/// whoever took over the program that uploads.
#[derive(Debug)]
pub struct NewestMap {
    path: PathBuf,
    storage: String,
    seen: Seen,
}

impl NewestMap {
    /// What the state folder says about the storage of `place`. A file about another storage says nothing about this one.
    ///
    /// # Errors
    ///
    /// [`MapLost::Unreadable`].
    pub fn open(state: &Path, place: &Place) -> Result<NewestMap, MapLost> {
        let storage = sha256_hex(text_of(&place.anchors).as_bytes());
        let path = state.join(MAP_FILE);
        let seen = match fs::File::open(&path) {
            Err(e) if e.kind() == ErrorKind::NotFound => Seen::Never,
            Err(_) => return Err(MapLost::Unreadable),
            Ok(file) => {
                let mut bytes = Vec::new();
                file.take(MAX_MAP_FILE).read_to_end(&mut bytes).map_err(|_| MapLost::Unreadable)?;
                let kept: Kept = serde_json::from_slice(&bytes).map_err(|_| MapLost::Unreadable)?;
                if kept.storage == storage {
                    Seen::At {
                        epoch: kept.epoch,
                        hash: kept.hash,
                        key_gen: kept.key_gen,
                    }
                } else {
                    Seen::Never
                }
            }
        };
        Ok(NewestMap { path, storage, seen })
    }

    /// Whether `paper` proves that the storage holds the piece. A newer map in it is written down before the answer is given.
    ///
    /// # Errors
    ///
    /// It proves nothing, or the newer map could not be written down.
    pub fn held(&mut self, papers: &dyn Papers, place: &Place, piece: (DropId, PackName), paper: &[u8]) -> Result<Held, Unproved> {
        let (held, seen) = papers.read(paper, place, &self.seen, piece).map_err(Unproved::Paper)?;
        if seen != self.seen {
            self.write(seen).map_err(Unproved::Map)?;
            self.seen = seen;
        }
        Ok(held)
    }

    fn write(&self, seen: Seen) -> Result<(), MapLost> {
        let Seen::At { epoch, hash, key_gen } = seen else {
            return Ok(());
        };
        let kept = Kept {
            storage: self.storage.clone(),
            epoch,
            hash,
            key_gen,
        };
        let temp = self.path.with_extension("new");
        let written = serde_json::to_vec(&kept).map_err(std::io::Error::other).and_then(|bytes| {
            let mut file = fs::File::create(&temp)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            fs::rename(&temp, &self.path)
        });
        written.map_err(|_| MapLost::NotWritten)
    }
}

/// Why a piece does not count as stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unproved {
    /// The spool does not give the paper.
    NoPaper,
    /// The paper does not prove it.
    Paper(NotProved),
    /// The newest map is not known, or could not be written down.
    Map(MapLost),
}

/// What happens to a piece whose paper did not prove it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// The paper goes. The program that uploads finds the piece without one and asks the storage again.
    AnotherPaper,
    /// What the storage has under this name is something else, so the mail is sealed again under new names.
    SealAgain,
    /// Paper and piece stay as they are, because another paper would say the same.
    Wait,
}

impl Unproved {
    /// The code that the status and the output of a pass show.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Unproved::NoPaper => "ack-unreadable",
            Unproved::Paper(NotProved::Unreadable | NotProved::Map(NoMap::Unreadable { .. })) => "ack-bad",
            Unproved::Paper(NotProved::OtherObject) => "ack-mismatch",
            Unproved::Paper(NotProved::TooFew(_)) => "ack-too-few",
            Unproved::Paper(NotProved::NoCheck) => "ack-unchecked",
            Unproved::Paper(NotProved::Map(NoMap::NotSigned | NoMap::OtherCluster { .. })) => "map-not-signed",
            Unproved::Paper(NotProved::Map(NoMap::Older { .. } | NoMap::ReplacedKey { .. })) => "map-old",
            Unproved::Paper(NotProved::Map(NoMap::Fork { .. })) => "map-two-with-one-number",
            Unproved::Paper(NotProved::Map(NoMap::NewerThanThisProgram { .. })) => "map-needs-update",
            Unproved::Map(MapLost::Unreadable) => "map-file-unreadable",
            Unproved::Map(MapLost::NotWritten) => "map-file-write",
        }
    }

    #[must_use]
    pub const fn next(&self) -> Next {
        match self {
            Unproved::Paper(NotProved::OtherObject) => Next::SealAgain,
            Unproved::NoPaper | Unproved::Paper(NotProved::Unreadable | NotProved::TooFew(_)) => Next::AnotherPaper,
            Unproved::Paper(NotProved::Map(
                NoMap::NotSigned
                | NoMap::OtherCluster { .. }
                | NoMap::Older { .. }
                | NoMap::Fork { .. }
                | NoMap::ReplacedKey { .. }
                | NoMap::Unreadable { .. },
            )) => Next::AnotherPaper,
            Unproved::Paper(NotProved::NoCheck | NotProved::Map(NoMap::NewerThanThisProgram { .. })) | Unproved::Map(_) => {
                Next::Wait
            }
        }
    }
}

#[cfg(test)]
#[path = "proof_test.rs"]
mod proof_test;
