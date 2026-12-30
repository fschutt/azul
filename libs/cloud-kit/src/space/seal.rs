//! The seal around everything that a drive puts into a space, and the pieces that a long object is cut into.
//!
//! The storage takes objects of about 4 MiB. A film of 700 MB is one object of the drive, so it goes up as 175 pieces: `data/3f/3f09`,
//! `data/3f/3f09.1`, `data/3f/3f09.2` and so on. The first piece says how long the whole object is. It goes up last, so an object that
//! has its first piece has all of them.
//!
//! Each piece is sealed with the key of the space (`K_seal`), together with its name and the id of the space. So a server that gives
//! out piece 7 in place of piece 5 is noticed, and so is one that gives out the object of another space.

use std::sync::Arc;

use azlin_content::{
    pack::{chunk_range, rebuild_entries, PackBuilder, PackGeometry, PackHeader, Padding, SealKey, SealedPack},
    units::PackLen,
    ChunkId, PackClass, SealedChunk,
};
use azlin_known::{Read, Why};
use azlin_seams::{Epoch, OsEntropy, SpaceId};
use azlin_wire::ids::RepositoryName;
use azul_crypto::{
    aead::{aead_open, aead_seal, AeadAlg},
    kdf::blake3_derive_key,
    limits::Limits,
    rng::OsRng,
};
use azul_storage::{meta::keys, DriveError};

/// The keys of a space, as this device has them.
///
/// A removal of a member makes a new key. What was sealed before stays under the older one, so a device asks for the key by the number
/// that stands beside the seal.
pub trait Keys: Send + Sync {
    /// The newest key that the member list names. New things are sealed with it.
    ///
    /// # Errors
    ///
    /// This device does not have it yet, and the reason is for a person. Then nothing is written: a member who was removed could read what is
    /// sealed with the key before.
    fn newest(&self) -> Result<SealKey, DriveError>;

    /// The key with this number. [`Read::NotThere`] says that the member list names no such key, or that this device never gets it. A key
    /// that is still on its way to this device is [`Read::NotKnown`].
    fn numbered(&self, epoch: Epoch) -> Read<SealKey>;
}

/// What the seal of a piece is bound to, besides its name and its space.
const OF_A_PIECE: &str = "azlin 2026-12 piece of an object in a space v1";

/// The start of the first piece: the form, the length of the object, and the length of the object that belongs to it.
const HEAD: usize = 1 + 8 + 8;
const FORM: u8 = 1;

/// How many bytes of an object lie in one piece. A blob of a pack holds 4 MiB and its seal.
pub(super) const PIECE: usize = 4 * 1024 * 1024 - HEAD;

/// The first piece of an object, opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct First {
    /// The length of the whole object.
    pub whole: u64,
    /// For the index of a pack, the length of the pack. 0 for everything else.
    pub beside: u64,
    pub bytes: Vec<u8>,
}

/// How many pieces an object of this length has. An empty one has its first piece too, because the length stands there.
pub(super) fn pieces_of(whole: u64) -> u64 {
    whole.div_ceil(PIECE as u64).max(1)
}

/// The name of a piece in the storage. The first one has the name of the object.
///
/// The bucket of an encrypted drive has the packs of its index in a hidden folder, `.azlin/meta/wal/3f09.pack`. The storage of a space takes
/// no hidden names, and there an entry of the log says what is what. So the pack is `wal/3f09.pack` there.
///
/// # Errors
///
/// The storage would not take this name.
pub(super) fn name_of(object: &str, piece: u64) -> Result<RepositoryName, DriveError> {
    let object = object.strip_prefix(keys::ROOT).unwrap_or(object);
    let text = match piece {
        0 => object.to_string(),
        later => format!("{object}.{later}"),
    };
    RepositoryName::parse(&text).map_err(|_| DriveError::InvalidKey {
        key: text,
        reason: "the storage has no such name",
    })
}

/// Seals and opens for one space.
#[derive(Clone)]
pub(super) struct Seals {
    space: SpaceId,
    keys: Arc<dyn Keys>,
}

impl Seals {
    pub(super) fn new(space: SpaceId, keys: Arc<dyn Keys>) -> Seals {
        Seals { space, keys }
    }

    pub(super) const fn space(&self) -> SpaceId {
        self.space
    }

    /// The number of the key that new things are sealed with.
    pub(super) fn newest(&self) -> Result<Epoch, DriveError> {
        Ok(self.keys.newest()?.epoch)
    }

    /// Somebody else has said that there is a key with this number. When the lists of this device do not name it yet, they are read anew by this
    /// question ([`Keys::numbered`]).
    pub(super) fn ask_for(&self, epoch: Epoch) {
        match self.keys.numbered(epoch) {
            // What this device has by now is asked with [`Seals::newest`].
            Read::Known(_) | Read::NotThere | Read::NotKnown(_) => {}
        }
    }

    /// The first piece of an object, or the only one.
    pub(super) fn first(&self, name: &RepositoryName, first: &First) -> Result<SealedPack, DriveError> {
        let mut plain = Vec::with_capacity(HEAD + first.bytes.len());
        plain.push(FORM);
        plain.extend_from_slice(&first.whole.to_le_bytes());
        plain.extend_from_slice(&first.beside.to_le_bytes());
        plain.extend_from_slice(&first.bytes);
        self.seal(name, &plain)
    }

    /// Reads [`Seals::first`].
    pub(super) fn open_first(&self, name: &RepositoryName, sealed: &[u8]) -> Read<First> {
        self.open(name, sealed).and_then(|plain| match read_first(&plain) {
            Some(first) => Read::Known(first),
            None => Read::NotKnown(Why::Unreadable),
        })
    }

    /// Seals these bytes under this name with the newest key.
    pub(super) fn seal(&self, name: &RepositoryName, plain: &[u8]) -> Result<SealedPack, DriveError> {
        let key = self.keys.newest()?;
        let beside = self.beside(name, key.epoch);
        let limits = Limits::default();
        let sealed = aead_seal(AeadAlg::XChaCha20Poly1305, key.key.expose(), &beside, plain, &limits, &mut OsRng)
            .map_err(|e| not_sealed(name, &e))?;
        let blob = SealedChunk::from_stored(&sealed).map_err(|e| not_sealed(name, &e))?;
        let geometry = PackGeometry::default();
        let mut pack = PackBuilder::new(self.space, PackClass::Repository, key, geometry, Padding::Buckets);
        pack.add(id_of(name), &blob).map_err(|e| not_sealed(name, &e))?;
        pack.finish(true, &mut OsEntropy).map_err(|e| not_sealed(name, &e))
    }

    /// Opens [`Seals::seal`]. [`Why::Unreadable`]: this device will never open it, because it is not what was stored under this name, or it
    /// asks for a key that the space does not have.
    pub(super) fn open(&self, name: &RepositoryName, sealed: &[u8]) -> Read<Vec<u8>> {
        let Some(header) = PackLen::from_len(sealed.len())
            .and_then(|whole| PackHeader::parse(sealed, whole).ok())
        else {
            return Read::NotKnown(Why::Unreadable);
        };
        let key = match self.keys.numbered(header.key_epoch) {
            Read::Known(key) => key,
            Read::NotThere => return Read::NotKnown(Why::Unreadable),
            Read::NotKnown(why) => return Read::NotKnown(why),
        };
        match self.opened(name, sealed, &header, &key) {
            Some(plain) => Read::Known(plain),
            None => Read::NotKnown(Why::Unreadable),
        }
    }

    fn opened(&self, name: &RepositoryName, sealed: &[u8], header: &PackHeader, key: &SealKey) -> Option<Vec<u8>> {
        let entries = rebuild_entries(sealed, &self.space, key).ok()?;
        let [only] = entries.as_slice() else {
            return None;
        };
        let place = chunk_range(only, header).ok()?;
        let blob = sealed.get(place.start.as_usize()..place.end.as_usize())?;
        let beside = self.beside(name, header.key_epoch);
        let plain = aead_open(AeadAlg::XChaCha20Poly1305, key.key.expose(), &beside, blob, &Limits::default());
        plain.ok().map(|plain| plain.to_vec())
    }

    /// What is sealed with a piece and does not stand in it.
    fn beside(&self, name: &RepositoryName, epoch: Epoch) -> Vec<u8> {
        let mut out = OF_A_PIECE.as_bytes().to_vec();
        out.extend_from_slice(self.space.as_bytes());
        out.extend_from_slice(&epoch.get().to_le_bytes());
        out.extend_from_slice(name.as_str().as_bytes());
        out
    }
}

fn read_first(plain: &[u8]) -> Option<First> {
    let (form, rest) = plain.split_first()?;
    let (whole, rest) = rest.split_first_chunk()?;
    let (beside, bytes) = rest.split_first_chunk()?;
    (*form == FORM).then(|| First {
        whole: u64::from_le_bytes(*whole),
        beside: u64::from_le_bytes(*beside),
        bytes: bytes.to_vec(),
    })
}

/// The id of the one line in the pack of a piece. Nobody looks it up, and it says no more than the name of the object does.
fn id_of(name: &RepositoryName) -> ChunkId {
    let whole = blake3_derive_key(OF_A_PIECE, name.as_str().as_bytes());
    let mut id = [0; 16];
    id.copy_from_slice(&whole[..16]);
    ChunkId::from_bytes(id)
}

fn not_sealed(name: &RepositoryName, why: &dyn std::fmt::Display) -> DriveError {
    DriveError::Io(format!("\"{}\" could not be sealed: {why}", name.as_str()))
}

#[cfg(test)]
#[path = "seal_test.rs"]
mod seal_test;
