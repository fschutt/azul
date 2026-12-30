//! Whether the storage holds a sealed mail for good.
//!
//! The mail is deleted at the server because of this answer, so nobody's word counts. The program that uploads has a network
//! and writes into the same folder: whoever takes it over can write any file there. What it brings is a paper with the signed
//! map of the storage and the receipts that the servers of the storage have signed. The client of the storage makes a
//! [`Stored`] from it, and only when enough different servers of that map have signed for this name and these bytes. It needs
//! no network for that.
//!
//! An example. The program that uploads is taken over. It throws a sealed mail away and says that it is stored. It has no
//! receipts for the hash that stands in the journal here, so the mail stays on the server.

use std::{
    fs,
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};

use azlin_client::{Anchors, NoMap, NotProved, Seen, Stored};
use azlin_cluster_map::names::MapHash;
use azlin_content::PackName;
use azlin_drop::handover::sha256_hex;
use azlin_regbase::{ObjectName, RequestId};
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
    /// The space of the drive.
    pub space: SpaceId,
    /// The request of this space that takes the mails in.
    pub request: RequestId,
}

impl Place {
    /// The name that the sealed file `name` of the spool has in the storage. `None`: it is no name of a spool file.
    #[must_use]
    pub fn object(&self, name: &str) -> Option<ObjectName> {
        let drop = name.parse().ok()?;
        Some(ObjectName::Drop {
            request: self.request,
            drop,
        })
    }

    /// 16 digits that stand for the storage and the space. When they change, the mails of the space before are in no storage
    /// that counts. Another request of the same space changes nothing.
    #[must_use]
    pub fn store(&self) -> String {
        let cluster = self.anchors.cluster.as_deref().unwrap_or_default();
        let text = format!("{}\n{cluster}\n{}", self.anchors.root, self.space);
        sha256_hex(text.as_bytes())[..16].to_string()
    }
}

/// The newest map as the file keeps it.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Kept {
    /// The storage it is of ([`Place::store`] without the space).
    storage: String,
    epoch: u64,
    hash: MapHash,
    key_gen: u32,
}

/// Why the file with the newest map does not say which one that is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapLost {
    /// It cannot be read. A map that is older than the one in it could be shown to this program now, so no paper counts until
    /// a person has looked at it.
    Unreadable,
    /// The newest map could not be written down.
    NotWritten,
}

impl MapLost {
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            MapLost::Unreadable => "map-file-unreadable",
            MapLost::NotWritten => "map-file-write",
        }
    }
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
        let storage = storage_of(&place.anchors);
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

    /// Whether the paper `paper` proves that the storage holds `name` with the bytes of `hash`. A newer map in it is written
    /// down before the answer is given.
    ///
    /// # Errors
    ///
    /// It proves nothing, or the newer map could not be written down.
    pub fn stored(&mut self, place: &Place, name: &ObjectName, hash: &PackName, paper: &[u8]) -> Result<Stored, Unproved> {
        let (stored, seen) = Stored::from_paper(paper, &place.anchors, &self.seen, place.space, name, hash)
            .map_err(Unproved::Paper)?;
        if seen != self.seen {
            self.write(seen).map_err(Unproved::Map)?;
            self.seen = seen;
        }
        Ok(stored)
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

/// 16 digits that stand for a storage.
fn storage_of(anchors: &Anchors) -> String {
    let cluster = anchors.cluster.as_deref().unwrap_or_default();
    sha256_hex(format!("{}\n{cluster}", anchors.root).as_bytes())[..16].to_string()
}

/// Why a mail does not count as stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unproved {
    /// The paper does not prove it.
    Paper(NotProved),
    /// The newest map is not known, or could not be written down.
    Map(MapLost),
}

/// What happens to a sealed file after a paper that did not prove it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// The paper goes. The program that uploads finds the file without one and asks the storage again.
    AnotherPaper,
    /// What the storage has under this name is something else, so the message is sealed again under a new name.
    SealAgain,
    /// Paper and file stay as they are, because another paper would say the same.
    Wait,
}

impl Unproved {
    /// The code that the status and the output of a pass show.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Unproved::Paper(NotProved::Unreadable | NotProved::Map(NoMap::Unreadable { .. })) => "ack-bad",
            Unproved::Paper(NotProved::OtherObject) => "ack-mismatch",
            Unproved::Paper(NotProved::TooFew(_)) => "ack-too-few",
            Unproved::Paper(NotProved::Map(NoMap::NotSigned | NoMap::OtherCluster { .. })) => "map-not-signed",
            Unproved::Paper(NotProved::Map(NoMap::Older { .. } | NoMap::ReplacedKey { .. })) => "map-old",
            Unproved::Paper(NotProved::Map(NoMap::Fork { .. })) => "map-two-with-one-number",
            Unproved::Paper(NotProved::Map(NoMap::NewerThanThisProgram { .. })) => "map-needs-update",
            Unproved::Map(lost) => lost.code(),
        }
    }

    #[must_use]
    pub const fn next(&self) -> Next {
        match self {
            Unproved::Paper(NotProved::OtherObject) => Next::SealAgain,
            Unproved::Paper(NotProved::Unreadable | NotProved::TooFew(_)) => Next::AnotherPaper,
            Unproved::Paper(NotProved::Map(why)) => match why {
                NoMap::NewerThanThisProgram { .. } => Next::Wait,
                NoMap::NotSigned
                | NoMap::OtherCluster { .. }
                | NoMap::Older { .. }
                | NoMap::Fork { .. }
                | NoMap::ReplacedKey { .. }
                | NoMap::Unreadable { .. } => Next::AnotherPaper,
            },
            Unproved::Map(_) => Next::Wait,
        }
    }
}

#[cfg(test)]
#[path = "proof_test.rs"]
mod proof_test;
