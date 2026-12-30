//! The list that a link opens (AZS2, planning/architecture.md section 5.12): the names of the shared
//! files, and for each file the places and the keys of its pieces. It is sealed with keys made of the
//! link's key ([`crate::open_key`]), so whoever has the link reads these files and none else.
//!
//! Example: Anna shares the folder `Offer` with 12 files. The list has these 12 names, relative to
//! `Offer`, and the keys of their pieces. The packs in which the pieces lie hold pieces of other files
//! too. A visitor may read those parts of the packs that [`SharedList::grants`] names, and has no key
//! for anything beside them.
//!
//! # What is not in it
//!
//! No label, no attribute, no name of a device, no name of the space or of a folder above the shared
//! one, and **no address of a server**: a visitor learns the servers from the signed seeds.
//! [`Source::Bucket`] is the exception for a bucket of one's own, where a signed address is the only
//! way to a pack.
//!
//! # The form
//!
//! The storage takes sealed packs and refuses other objects, so the list is a pack: AZP2 of the class
//! `Repository` with one AZL2 piece. The key of the piece and the key of the trailer come from the
//! link's key. The piece is a CBOR map:
//!
//! | key | value |
//! |---|---|
//! | 1 | the version, 2 |
//! | 2 | when it was made, in seconds since 1970 |
//! | 3 | the files: `[name, size, BLAKE3, transform or null, [piece, ...]]` |
//! | 4 | for a bucket: `[space, [[pack, address], ...]]` |
//!
//! A piece is `[full, length, pack, offset, stored length]` as in a pointer, and a transform is `[id,
//! length, parameters]`.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    sync::Arc,
};

use azlin_cbor::{decode_secret, encode, IntMap, IntMapBuilder, Limits, SecretValue, Value};
use azlin_content::{
    chunk::blob,
    limits::MAX_CHUNK,
    open_chunk,
    pack::{
        chunk_range, rebuild_entries, AddOutcome, PackBuilder, PackGeometry, PackHeader, Padding,
        SealKey, SealedPack,
    },
    pointer::{ChunkList, PointerV2, TransformRef, MAX_TRANSFORM_PARAMS},
    seal_stored, ChunkError, ChunkLen, ChunkRef, Codec, CodecError, Compressor, FileSize, Full,
    OpenAs, PackClass, PackId, PackLen, PackOffset, StoredOnly,
};
use azlin_keys::{Entropy, Epoch, Secret, SpaceId};
use azlin_wire::{
    ids::ObjectName,
    limits::LINK_GRANTS_MOST,
    values::{List, ReadBytes, ReadLength},
    verbs::{LinkGrant, PartOfObject},
};
use azul_crypto::{
    hash::Blake3Hasher,
    kdf::{kdf, Context},
};
use zeroize::Zeroizing;

use crate::names;

const PIECE: Context = Context("azlin-linkkit key of the list v2");
const TRAILER: Context = Context("azlin-linkkit key of the trailer of the list v2");
/// The version that is written and read.
const VERSION: u64 = 2;
/// The most files of a list: a browser reads the whole list, and may be a phone's.
pub const FILES_MOST: usize = 10_000;
/// The longest name with its folders, in bytes.
pub const NAME_MOST: usize = 4096;
/// The longest address of a pack in a bucket: a signed one with a session token has some thousand bytes.
pub const ADDRESS_MOST: usize = 8192;
/// The largest file that is stored in a smaller form and read, in bytes, and the largest such form. It has to stand in
/// the memory as a whole. The apps make one of files up to 64 MiB.
pub const PACKED_MOST: u64 = 256 << 20;
/// Of the CBOR. The piece that holds it is not larger.
const LIMITS: Limits = Limits {
    max_input: MAX_CHUNK.get(),
    max_depth: 12,
    max_items: 1 << 17,
    max_total_items: 1 << 20,
    max_text: MAX_CHUNK.get(),
};

/// Why a list was not made.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotMade {
    /// There is no file in it.
    #[error("there is nothing to share")]
    Empty,
    /// More files, or more pieces, than one link opens. The person shares a folder below it.
    #[error("these are more files than one link opens")]
    TooMuch,
    /// The pieces of a file are not as long as the file, or their list belongs to another version of it, or
    /// a pack in the bucket has no address. The index of the drive is damaged.
    #[error("a file of the drive is not described as it should be")]
    BadFile,
    /// The computer gave no random bytes, or a cipher refused.
    #[error("the list could not be sealed")]
    Crypto,
}

/// Why a list does not open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotRead {
    /// Another key, another password, another space, or a changed byte. Nobody can tell which.
    #[error("the list of this link does not open")]
    Closed,
    /// A newer program made it.
    #[error("the list of this link was made by a newer program")]
    Newer,
}

/// Why a file of a link cannot be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Unreadable {
    /// What was fetched is not the file of the list.
    #[error("the bytes are not those of the file")]
    Changed,
    /// The bytes are the right ones, and this program does not know the way in which they are packed. Example: a photo in the smaller form of
    /// a later version. The same link opens in a newer program.
    #[error("this program cannot open the file")]
    NotInThisProgram,
}

impl From<ChunkError> for Unreadable {
    /// The byte that names the codec is looked at only in a piece that opens with its key. So a server cannot have a file called too new.
    fn from(why: ChunkError) -> Unreadable {
        match why {
            ChunkError::BadCodec(_) | ChunkError::Codec(CodecError::Unsupported(_)) => {
                Unreadable::NotInThisProgram
            }
            ChunkError::EmptyChunk
            | ChunkError::TooLong
            | ChunkError::Truncated
            | ChunkError::Auth
            | ChunkError::LengthMismatch
            | ChunkError::ContentMismatch
            | ChunkError::IdMismatch
            | ChunkError::Codec(CodecError::Damaged | CodecError::TooLong | CodecError::Failed) => {
                Unreadable::Changed
            }
        }
    }
}

/// Where the packs are.
#[derive(Clone, PartialEq, Eq)]
pub enum Source {
    /// In an Azlin storage: `object_get` with the credential of the link.
    Storage,
    /// In a bucket of one's own: a signed address for each pack.
    Bucket(BTreeMap<PackId, String>),
}

/// A signed address opens a pack for whoever has it, so none is shown.
impl fmt::Debug for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Source::Storage => f.write_str("Storage"),
            Source::Bucket(addresses) => write!(f, "Bucket({} packs)", addresses.len()),
        }
    }
}

/// A file of the list. Its pieces hold keys, so it has no `Clone`, and `Debug` shows no name.
#[derive(PartialEq, Eq)]
pub struct SharedFile {
    /// The name relative to what is shared, with `/` between folders. In an opened list no part of it
    /// leads out of a folder ([`names`]). Whoever writes the file still opens the path below a folder,
    /// with `azlin_beneath`.
    pub name: String,
    /// The bytes of the file.
    pub size: FileSize,
    /// Its BLAKE3 hash.
    pub blake3: [u8; 32],
    /// How the pieces were made from the file: a photo is stored in a smaller form that gives the same
    /// bytes back.
    pub transform: Option<TransformRef>,
    /// The pieces in their order.
    pub chunks: Vec<ChunkRef>,
}

impl fmt::Debug for SharedFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "SharedFile({} bytes, {} pieces)",
            self.size,
            self.chunks.len()
        )
    }
}

impl SharedFile {
    /// A file of a drive under the name `name`. `list` is the opened list of the pieces of a file that
    /// has very many of them ([`ChunkList::Object`]). For the others it is `None`.
    ///
    /// # Errors
    ///
    /// [`NotMade::BadFile`]: the list is missing, or it is the one of another version of the file.
    pub fn of(
        name: String,
        version: &PointerV2,
        list: Option<&[ChunkRef]>,
    ) -> Result<SharedFile, NotMade> {
        let pieces = match (&version.chunks, list) {
            (ChunkList::Inline(pieces), _) => pieces.as_slice(),
            (ChunkList::Object(named), Some(list))
                if usize::try_from(named.count) == Ok(list.len()) =>
            {
                list
            }
            (ChunkList::Object(_), Some(_) | None) => return Err(NotMade::BadFile),
        };
        let file = SharedFile {
            name,
            size: version.size,
            blake3: version.blake3,
            transform: version.transform.clone(),
            chunks: pieces.iter().map(ChunkRef::duplicate).collect(),
        };
        file.is_sound().then_some(file).ok_or(NotMade::BadFile)
    }

    /// The bytes that the pieces give together.
    fn length_of_pieces(&self) -> FileSize {
        self.transform
            .as_ref()
            .map_or(self.size, |transform| transform.out_len)
    }

    /// Whether it comes back only as a whole, and is too large for that.
    fn fits_no_memory(&self) -> bool {
        self.transform
            .as_ref()
            .is_some_and(|transform| self.size.get().max(transform.out_len.get()) > PACKED_MOST)
    }

    fn is_sound(&self) -> bool {
        let sum = self.chunks.iter().try_fold(FileSize::ZERO, |sum, chunk| {
            chunk
                .check()
                .ok()
                .and_then(|()| sum.checked_add_chunk(chunk.raw_len))
        });
        sum == Some(self.length_of_pieces())
            && !self.name.is_empty()
            && self.name.len() <= NAME_MOST
    }
}

/// The list of a link.
#[derive(Debug, PartialEq, Eq)]
pub struct SharedList {
    /// The space whose packs these are.
    pub space: SpaceId,
    /// When it was made, in seconds since 1970, by the clock of the one who made it.
    pub made: u64,
    /// Where the packs are.
    pub source: Source,
    /// The files.
    pub files: Vec<SharedFile>,
}

/// The two keys of a list.
struct Keys {
    piece: Full,
    trailer: SealKey,
}

impl Keys {
    fn of(link: &[u8; 32]) -> Result<Keys, azul_crypto::CryptoError> {
        let one = |context: &Context| {
            let mut key = Zeroizing::new([0u8; 32]);
            kdf(context, &[link], key.as_mut_slice()).map(|()| Secret::from_bytes(*key))
        };
        Ok(Keys {
            piece: Full::from_secret(one(&PIECE)?),
            trailer: SealKey {
                epoch: Epoch::FIRST,
                key: one(&TRAILER)?,
            },
        })
    }
}

/// The space in the seal of a list. A visitor of a storage hears the space from the server, and with a
/// wrong one the list does not open. For a bucket nobody tells it before the list is open.
fn sealed_for(space: &SpaceId, source: &Source) -> SpaceId {
    match source {
        Source::Storage => *space,
        Source::Bucket(_) => SpaceId::from_bytes([0; 16]),
    }
}

impl SharedList {
    /// Seals the list with the key that opens the link ([`crate::open_key`]). The result is stored like
    /// every other pack. The storage keeps it as long as a link needs it, and no index names it, so the
    /// cleaning after the end of the link takes it away.
    ///
    /// # Errors
    ///
    /// See [`NotMade`]. A list that this function makes is one that [`SharedList::open`] opens.
    pub fn seal(&self, link: &[u8; 32], entropy: &mut dyn Entropy) -> Result<SealedPack, NotMade> {
        if self.files.is_empty() {
            return Err(NotMade::Empty);
        }
        if self.files.len() > FILES_MOST {
            return Err(NotMade::TooMuch);
        }
        if !self.files.iter().all(SharedFile::is_sound) || !self.has_every_address() {
            return Err(NotMade::BadFile);
        }
        let tree = SecretValue::new(self.to_value()?);
        // The files are sound and few enough, so the only thing left to break is the length.
        let plain = Zeroizing::new(encode(tree.as_value(), &LIMITS).map_err(|_| NotMade::TooMuch)?);
        let keys = Keys::of(link).map_err(|_| NotMade::Crypto)?;
        let space = sealed_for(&self.space, &self.source);
        let id = keys.piece.chunk_id();
        let piece = seal_stored(&space, &keys.piece, &id, Codec::Stored, &plain)
            .map_err(|_| NotMade::TooMuch)?;
        let mut pack = PackBuilder::new(
            space,
            PackClass::Repository,
            keys.trailer,
            PackGeometry::DEFAULT,
            Padding::default(),
        );
        match pack.add(id, &piece).map_err(|_| NotMade::Crypto)? {
            AddOutcome::Fits => pack.finish(true, entropy).map_err(|_| NotMade::Crypto),
            AddOutcome::Full | AddOutcome::TooBigForAnyPack => Err(NotMade::TooMuch),
        }
    }

    /// Opens the list `sealed` of a link of the space `space`.
    ///
    /// # Errors
    ///
    /// See [`NotRead`]. The reasons that a stranger could learn something from are one.
    pub fn open(sealed: &[u8], space: &SpaceId, link: &[u8; 32]) -> Result<SharedList, NotRead> {
        SharedList::read(
            &opened(sealed, space, link).ok_or(NotRead::Closed)?,
            Some(*space),
        )
    }

    /// Opens the list `sealed` that lies in a bucket of one's own.
    ///
    /// # Errors
    ///
    /// See [`NotRead`].
    pub fn open_of_bucket(sealed: &[u8], link: &[u8; 32]) -> Result<SharedList, NotRead> {
        let nowhere = SpaceId::from_bytes([0; 16]);
        SharedList::read(
            &opened(sealed, &nowhere, link).ok_or(NotRead::Closed)?,
            None,
        )
    }

    /// The parts of the packs that a visitor may read: what `link_create` and a new version of a live
    /// folder name. Parts that touch are one.
    ///
    /// # Errors
    ///
    /// [`NotMade::TooMuch`]: more parts than a link may have.
    pub fn grants(&self) -> Result<List<LinkGrant, 0, LINK_GRANTS_MOST>, NotMade> {
        let mut parts: BTreeMap<PackId, Vec<(u64, u64)>> = BTreeMap::new();
        for chunk in self.files.iter().flat_map(|file| &file.chunks) {
            let from = u64::from(chunk.offset.get());
            parts
                .entry(chunk.pack)
                .or_default()
                .push((from, from + u64::from(chunk.stored_len.get())));
        }
        let mut grants = Vec::new();
        for (id, mut parts) in parts {
            parts.sort_unstable();
            let mut joined: Vec<(u64, u64)> = Vec::with_capacity(parts.len());
            for (from, end) in parts {
                match joined.last_mut() {
                    Some((_, last)) if from <= *last => *last = end.max(*last),
                    Some(_) | None => joined.push((from, end)),
                }
            }
            for (from, end) in joined {
                let part = ReadBytes::new(from).zip(ReadLength::new(end - from));
                let (from, count) = part.ok_or(NotMade::BadFile)?;
                grants.push(LinkGrant {
                    object: ObjectName::Pack { id },
                    part: PartOfObject::Bytes { from, count },
                });
            }
        }
        List::new(grants).ok_or(NotMade::TooMuch)
    }

    fn has_every_address(&self) -> bool {
        match &self.source {
            Source::Storage => true,
            Source::Bucket(addresses) => {
                let good = |pack: &PackId| {
                    addresses
                        .get(pack)
                        .is_some_and(|address| !address.is_empty() && address.len() <= ADDRESS_MOST)
                };
                self.files
                    .iter()
                    .flat_map(|file| &file.chunks)
                    .all(|chunk| good(&chunk.pack))
            }
        }
    }

    fn to_value(&self) -> Result<Value, NotMade> {
        let mut files = Vec::with_capacity(self.files.len());
        for file in &self.files {
            let mut chunks = Vec::with_capacity(file.chunks.len());
            chunks.extend(file.chunks.iter().map(chunk_to_value));
            let transform = file.transform.as_ref().map_or(Value::Null, |transform| {
                Value::Array(vec![
                    Value::Uint(u64::from(transform.id)),
                    Value::Uint(transform.out_len.get()),
                    transform.params.clone(),
                ])
            });
            files.push(Value::Array(vec![
                Value::Text(file.name.clone()),
                Value::Uint(file.size.get()),
                Value::Bytes(file.blake3.to_vec()),
                transform,
                Value::Array(chunks),
            ]));
        }
        let map = IntMapBuilder::new()
            .put(1, Value::Uint(VERSION))
            .put(2, Value::Uint(self.made))
            .put(3, Value::Array(files));
        let map = match &self.source {
            Source::Storage => map,
            Source::Bucket(addresses) => {
                let rows = addresses.iter().map(|(pack, address)| {
                    Value::Array(vec![
                        Value::Bytes(pack.as_bytes().to_vec()),
                        Value::Text(address.clone()),
                    ])
                });
                map.put(
                    4,
                    Value::Array(vec![
                        Value::Bytes(self.space.as_bytes().to_vec()),
                        Value::Array(rows.collect()),
                    ]),
                )
            }
        };
        map.build().map_err(|_| NotMade::BadFile)
    }

    /// Reads the CBOR of an opened list. `space` is the one that a server told, and a list of a bucket has
    /// it inside.
    fn read(plain: &[u8], space: Option<SpaceId>) -> Result<SharedList, NotRead> {
        let tree = decode_secret(plain, &LIMITS).map_err(|_| NotRead::Closed)?;
        let mut map = IntMap::new(tree.as_value()).map_err(|_| NotRead::Closed)?;
        match map.req_u64(1) {
            Ok(VERSION) => {}
            Ok(newer) if newer > VERSION => return Err(NotRead::Newer),
            Ok(_) | Err(_) => return Err(NotRead::Closed),
        }
        let made = map.req_u64(2).map_err(|_| NotRead::Closed)?;
        let rows = map.req_array(3).map_err(|_| NotRead::Closed)?;
        let bucket = map.opt_array(4).map_err(|_| NotRead::Closed)?;
        map.finish().map_err(|_| NotRead::Closed)?;
        if rows.is_empty() || rows.len() > FILES_MOST {
            return Err(NotRead::Closed);
        }
        let mut files = Vec::with_capacity(rows.len());
        for row in rows {
            files.push(file_from_value(row).ok_or(NotRead::Closed)?);
        }
        let shown = names::plain(files.iter().map(|file| file.name.as_str()));
        for (file, name) in files.iter_mut().zip(shown) {
            file.name = name;
        }
        let (space, source) = match (bucket, space) {
            (None, Some(space)) => (space, Source::Storage),
            (Some([own, addresses]), None) => {
                bucket_from_values(own, addresses).ok_or(NotRead::Closed)?
            }
            (Some(_), _) | (None, None) => return Err(NotRead::Closed),
        };
        let list = SharedList {
            space,
            made,
            source,
            files,
        };
        if list.has_every_address() {
            Ok(list)
        } else {
            Err(NotRead::Closed)
        }
    }
}

/// The CBOR in a sealed list. `None` for whatever is wrong with it.
fn opened(sealed: &[u8], space: &SpaceId, link: &[u8; 32]) -> Option<Zeroizing<Vec<u8>>> {
    let keys = Keys::of(link).ok()?;
    let entries = rebuild_entries(sealed, space, &keys.trailer).ok()?;
    let [entry] = entries.as_slice() else {
        return None;
    };
    let header = PackHeader::parse(sealed, PackLen::from_len(sealed.len())?).ok()?;
    let range = chunk_range(entry, &header).ok()?;
    let piece = sealed.get(range.start.as_usize()..range.end.as_usize())?;
    let length = ChunkLen::from_len(piece.len().checked_sub(blob::OVERHEAD)?)?;
    open_chunk(
        space,
        &keys.piece,
        &entry.id,
        piece,
        length,
        OpenAs::Share,
        &StoredOnly,
    )
    .ok()
}

fn chunk_to_value(chunk: &ChunkRef) -> Value {
    Value::Array(vec![
        Value::Bytes(chunk.full.expose().to_vec()),
        Value::Uint(u64::from(chunk.raw_len.get())),
        Value::Bytes(chunk.pack.as_bytes().to_vec()),
        Value::Uint(u64::from(chunk.offset.get())),
        Value::Uint(u64::from(chunk.stored_len.get())),
    ])
}

fn chunk_from_value(value: &Value) -> Option<ChunkRef> {
    let [full, raw_len, pack, offset, stored_len] = value.as_array()? else {
        return None;
    };
    let number = |value: &Value| u32::try_from(value.as_uint()?).ok();
    let chunk = ChunkRef {
        full: Full::from_slice(full.as_bytes()?)?,
        raw_len: ChunkLen::new(number(raw_len)?)?,
        pack: PackId::from_bytes(pack.as_bytes()?.try_into().ok()?),
        offset: PackOffset::new(number(offset)?),
        stored_len: ChunkLen::new(number(stored_len)?)?,
    };
    Some(chunk)
}

fn file_from_value(value: &Value) -> Option<SharedFile> {
    let [name, size, blake3, transform, rows] = value.as_array()? else {
        return None;
    };
    let transform = match transform {
        Value::Null => None,
        other => Some(transform_from_value(other)?),
    };
    let rows = rows.as_array()?;
    // With its exact length: a vector that grows would leave a copy of the keys behind.
    let mut chunks = Vec::with_capacity(rows.len());
    for row in rows {
        chunks.push(chunk_from_value(row)?);
    }
    let file = SharedFile {
        name: name.as_text()?.to_string(),
        size: FileSize::new(size.as_uint()?),
        blake3: blake3.as_bytes()?.try_into().ok()?,
        transform,
        chunks,
    };
    file.is_sound().then_some(file)
}

fn transform_from_value(value: &Value) -> Option<TransformRef> {
    let [id, out_len, params] = value.as_array()? else {
        return None;
    };
    let few = Limits {
        max_input: u32::try_from(MAX_TRANSFORM_PARAMS).ok()?,
        ..LIMITS
    };
    encode(params, &few).ok()?;
    Some(TransformRef {
        id: u16::try_from(id.as_uint()?).ok()?,
        out_len: FileSize::new(out_len.as_uint()?),
        params: params.clone(),
    })
}

fn bucket_from_values(space: &Value, rows: &Value) -> Option<(SpaceId, Source)> {
    let space = SpaceId::from_bytes(space.as_bytes()?.try_into().ok()?);
    let mut addresses = BTreeMap::new();
    for row in rows.as_array()? {
        let [pack, address] = row.as_array()? else {
            return None;
        };
        addresses.insert(
            PackId::from_bytes(pack.as_bytes()?.try_into().ok()?),
            address.as_text()?.to_string(),
        );
    }
    Some((space, Source::Bucket(addresses)))
}

/// The packs in which the pieces of `files` lie, each once: for these a list of a bucket needs an address.
#[must_use]
pub fn packs_of(files: &[SharedFile]) -> BTreeSet<PackId> {
    files
        .iter()
        .flat_map(|file| &file.chunks)
        .map(|chunk| chunk.pack)
        .collect()
}

// ---- reading a file ----

/// What unpacks a piece, and what gives a file back from its smaller form. `azlin-compress` stands
/// behind it in every program.
pub trait Unpack: Compressor {
    /// The file from the bytes of its pieces: exactly `size` bytes.
    ///
    /// # Errors
    ///
    /// [`Unreadable::Changed`] for bytes that this transform did not make, [`Unreadable::NotInThisProgram`] for a transform that this program does
    /// not have.
    fn undo(
        &self,
        transform: &TransformRef,
        pieces: &[u8],
        size: FileSize,
    ) -> Result<Zeroizing<Vec<u8>>, Unreadable>;
}

/// The bytes that a [`Reading`] needs next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Need {
    /// Of which pack.
    pub pack: PackId,
    /// From which byte on.
    pub from: u32,
    /// How many.
    pub length: u32,
}

impl SharedList {
    /// Where the piece `piece` of the file `file` lies, both counted from 0. `None` when there is none.
    #[must_use]
    pub fn need(&self, file: usize, piece: usize) -> Option<Need> {
        let chunk = self.files.get(file)?.chunks.get(piece)?;
        Some(Need {
            pack: chunk.pack,
            from: chunk.offset.get(),
            length: chunk.stored_len.get(),
        })
    }

    /// Opens the bytes `sealed` of [`SharedList::need`]. For a file with a transform they are a part of its smaller form.
    ///
    /// # Errors
    ///
    /// See [`Unreadable`].
    pub fn open_piece(
        &self,
        file: usize,
        piece: usize,
        sealed: &[u8],
        unpack: &dyn Unpack,
    ) -> Result<Zeroizing<Vec<u8>>, Unreadable> {
        let file = self.files.get(file).ok_or(Unreadable::Changed)?;
        let chunk = file.chunks.get(piece).ok_or(Unreadable::Changed)?;
        if file.fits_no_memory() {
            return Err(Unreadable::NotInThisProgram);
        }
        Ok(open_chunk(
            &self.space,
            &chunk.full,
            &chunk.id(),
            sealed,
            chunk.raw_len,
            OpenAs::Share,
            unpack,
        )?)
    }
}

/// A file that is being read, piece by piece, so a file of any size goes through a small memory. Every
/// piece is checked before anybody sees it, and [`Reading::end`] says whether the file is whole.
///
/// ```text
/// while let Some(need) = reading.needs() {
///     let sealed = fetch(need);
///     write(reading.give(&sealed, &unpack)?);
/// }
/// reading.end()?; // only now the file gets its name
/// ```
pub struct Reading {
    list: Arc<SharedList>,
    file: usize,
    /// How many pieces were given.
    given: usize,
    size: u64,
    hash: Blake3Hasher,
    /// The pieces of a file with a transform: it comes back only as a whole.
    pieces: Zeroizing<Vec<u8>>,
}

impl fmt::Debug for Reading {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Reading(file {}, {} pieces given)",
            self.file, self.given
        )
    }
}

impl Reading {
    /// Begins with the file number `file`. `None` when there is none.
    #[must_use]
    pub fn new(list: Arc<SharedList>, file: usize) -> Option<Reading> {
        list.files.get(file)?;
        Some(Reading {
            list,
            file,
            given: 0,
            size: 0,
            hash: Blake3Hasher::new(),
            pieces: Zeroizing::default(),
        })
    }

    fn file(&self) -> Option<&SharedFile> {
        self.list.files.get(self.file)
    }

    /// What to fetch now. `None` after the last piece.
    #[must_use]
    pub fn needs(&self) -> Option<Need> {
        self.list.need(self.file, self.given)
    }

    /// Where the pack of the next piece downloads, for a list of a bucket.
    #[must_use]
    pub fn address(&self) -> Option<&str> {
        match &self.list.source {
            Source::Storage => None,
            Source::Bucket(addresses) => addresses.get(&self.needs()?.pack).map(String::as_str),
        }
    }

    /// Takes the bytes of [`Reading::needs`] and gives the next bytes of the file. For a photo and a
    /// document there may be none before the last piece.
    ///
    /// # Errors
    ///
    /// See [`Unreadable`]. The file cannot be read on then.
    pub fn give(
        &mut self,
        sealed: &[u8],
        unpack: &dyn Unpack,
    ) -> Result<Zeroizing<Vec<u8>>, Unreadable> {
        let list = Arc::clone(&self.list);
        let file = list.files.get(self.file).ok_or(Unreadable::Changed)?;
        let piece = list.open_piece(self.file, self.given, sealed, unpack)?;
        self.given += 1;
        let bytes = match &file.transform {
            None => piece,
            Some(transform) => {
                self.pieces.extend_from_slice(&piece);
                if self.given < file.chunks.len() {
                    return Ok(Zeroizing::default());
                }
                unpack.undo(transform, &std::mem::take(&mut self.pieces), file.size)?
            }
        };
        self.size += bytes.len() as u64;
        self.hash.update(&bytes);
        Ok(bytes)
    }

    /// Whether all of the file was given, and whether it is the one of the list.
    ///
    /// # Errors
    ///
    /// [`Unreadable::Changed`].
    pub fn end(&self) -> Result<(), Unreadable> {
        let file = self.file().ok_or(Unreadable::Changed)?;
        let whole = self.given == file.chunks.len()
            && self.size == file.size.get()
            && self.hash.snapshot() == file.blake3;
        whole.then_some(()).ok_or(Unreadable::Changed)
    }
}

#[cfg(test)]
#[path = "list_test.rs"]
mod list_test;
