//! The files of an encrypted drive as chunks.
//!
//! A file is cut into chunks of 256 KiB to 4 MiB, at places that its content gives. Chunks that the drive has already are not uploaded a second time.
//! The new ones go into packs of a few MiB, and a pack is one object of the bucket, or of the storage of a space.
//!
//! Example: Anna changes one page in a file of 500 MiB. The cut finds the same places again on both sides of the page, so one chunk or two are new, and
//! one small pack goes up. Her older version stays whole: its pointer names the old chunk.
//!
//! # Where things lie
//!
//! | what | where |
//! |---|---|
//! | the packs | on the [`PackShelf`]: the user's bucket, or the storage of a space |
//! | the pointer of a file: its size, its hash, its chunks | in the tree of the index, under the name of the file |
//! | the index of the chunks: in which pack each one is today | in the same tree, in `.azlin/chunks` |
//! | the chunk list of a file with more than 1,024 chunks | in the same tree, in `.azlin/lists` |
//! | the places that this device has seen itself | in a sealed file of this device ([`known`]) |
//!
//! The index of the chunks changes in the same entry as the files. So no device sees a file whose packs are not in the index yet.
//!
//! # An upload
//!
//! 1. The file is cut, and each chunk is looked up. A new one is sealed and goes into a pack, and full packs go up while the rest is still read ([`up`]).
//! 2. The packs are written down as stored. When the program ends now, the next try finds them and sends only the rest.
//! 3. One entry names the packs and the file. If another device was faster, only this step is done again.
//!
//! # The parts
//!
//! | part | what it holds |
//! |---|---|
//! | [`file`] | the pointer of one version of a file |
//! | [`keys`] | the keys of the chunks and of the packs |
//! | [`own`] | the packs in a bucket or a folder of the user |
//! | [`places`] | what the index of the drive does for the chunks |
//! | [`known`] | what this device knows from its own experience |
//! | [`squeeze`], [`whole`] | the compression of one chunk, and of a whole file |
//! | [`lists`] | the chunk lists of long files |
//! | [`up`], [`down`] | writes and reads files |
//! | [`clean`] | takes packs out that no file needs any more |
//! | [`join`] | two states of the index of the chunks that went on apart |

pub(crate) mod clean;
mod down;
mod drive;
pub mod file;
pub(crate) mod join;
pub mod keys;
pub(crate) mod known;
pub(crate) mod lists;
pub mod own;
pub mod places;
#[cfg(test)]
pub(crate) mod shared_test;
mod squeeze;
mod up;
mod whole;

use std::{
    ops::Range,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use azlin_content::{
    dedup::Trusted,
    index::{ChunkIndex, ChunkLoc, NotOpened, NotRead, PackChange, Safe, ShardName, Shards},
    pack::SealedPack,
    prune::{Became, Listed, Takes},
    ChunkError, ChunkLen, Full, PackId, PackName, PackSummary,
};
use azlin_keys::{DeviceId, SpaceId, UnixTime};
use zeroize::Zeroizing;

pub use file::ChunkedFile;
pub use keys::ContentKeys;

use self::{
    down::Cache,
    known::Known,
    places::{ChunkPlaces, Files, Look},
    squeeze::Squeeze,
};
use crate::{crypto::DriveKey, encrypted::NameIndex, DriveError};

/// The name of the note with the keys, in the folder of the index of the chunks.
pub(crate) const KEYS: &str = "keys";

/// Where the packs of a drive lie, and who has the keys.
///
/// There are two: a bucket or a folder that belongs to the user ([`own::OwnShelf`]), and the storage of a space, which counts what an entry needs and frees.
pub trait PackShelf: Send + Sync {
    /// The keys of the drive. `note` is what the drive itself says about them, as [`PackShelf::note`] wrote it.
    ///
    /// # Errors
    ///
    /// This device does not have them, or the note cannot be read.
    fn keys(&self, note: Option<&[u8]>) -> Result<ContentKeys, DriveError>;

    /// The note that belongs into the drive from now on. `None`: the one that is there is right, or this drive needs none.
    ///
    /// # Errors
    ///
    /// As [`PackShelf::keys`].
    fn note(&self, there: Option<&[u8]>) -> Result<Option<Vec<u8>>, DriveError>;

    /// Stores a pack and waits until it is safe there. A pack that is there already may be stored again: its name comes from its bytes.
    ///
    /// # Errors
    ///
    /// The storage did not take it, or did not answer. A full account is [`is_full`].
    fn store(&self, space: SpaceId, pack: &SealedPack) -> Result<Box<dyn Safe + Send>, DriveError>;

    /// The proof for a pack that this device stored some time ago and that no entry names yet. `None`: the storage does not have it any more.
    ///
    /// # Errors
    ///
    /// The storage did not answer.
    fn stored_before(&self, space: SpaceId, pack: &PackSummary) -> Result<Option<Box<dyn Safe + Send>>, DriveError>;

    /// Reads a part of a pack. It gives exactly so many bytes, or an error.
    ///
    /// # Errors
    ///
    /// [`DriveError::NotFound`] when the storage says that it has no such pack.
    fn read(&self, space: SpaceId, pack: PackId, part: Range<u64>) -> Result<Vec<u8>, DriveError>;

    /// The next entry of the drive has this change of the packs. It is said on every try, right before the entry is written, and the last word counts.
    ///
    /// # Errors
    ///
    /// The entry is not written then.
    fn goes_with_the_entry(&self, change: &PackChange) -> Result<(), DriveError>;

    /// How much the place still takes.
    ///
    /// # Errors
    ///
    /// It is not known.
    fn takes(&self) -> Result<Takes, DriveError>;

    /// Who looks at an order to delete before it is done.
    fn judge(&self) -> Judges;

    /// The packs that lie there.
    ///
    /// # Errors
    ///
    /// The list was not read to its end.
    fn listed(&self, space: SpaceId) -> Result<Vec<Listed>, DriveError>;

    /// Deletes packs. One answer for each, in the order of the names. `None`: no answer came.
    fn delete(&self, space: SpaceId, packs: &[PackName]) -> Option<Vec<Became>>;
}

/// Who looks at an order to delete.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Judges {
    /// An Azlin storage: it refuses to delete what a head or a link needs, and can bring back what was deleted.
    Storage,
    /// Nobody. What is deleted is gone, so a pack stays for some time after the entry that took it out.
    Nobody,
}

/// Whether the storage refused a pack because the account is full.
#[must_use]
pub fn is_full(why: &DriveError) -> bool {
    crate::packing::drive_full(why)
}

/// How new files are written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewFiles {
    /// As chunks in packs.
    Chunks,
    /// As objects of their own, or in the packs of small files from before. Files that other devices have written as chunks are read all the same.
    Objects,
}

/// What the drive of one device needs for its chunks.
pub struct ContentSetup {
    pub shelf: Arc<dyn PackShelf>,
    pub new_files: NewFiles,
    /// This device. New files name it as their author.
    pub device: DeviceId,
    /// The folder of this device for this drive. `None` keeps what it learns in memory, and then a file that was cut off begins anew.
    pub folder: Option<PathBuf>,
}

/// The chunks of one drive.
pub struct ContentStore {
    index: Arc<dyn NameIndex>,
    shelf: Arc<dyn PackShelf>,
    new_files: NewFiles,
    device: DeviceId,
    folder: Option<PathBuf>,
    /// Seals what this device writes down.
    notes: DriveKey,
    state: Mutex<State>,
    cache: Mutex<Cache>,
}

#[derive(Default)]
struct State {
    opened: Option<Arc<Opened>>,
    known: Option<Known>,
}

/// The index of the chunks in one state of the drive.
pub(crate) struct Opened {
    /// The name of the state ([`places::State`]).
    pub(crate) state: String,
    pub(crate) note: Option<Vec<u8>>,
    pub(crate) keys: Arc<ContentKeys>,
    pub(crate) index: ChunkIndex,
}

/// The objects of a stored index, which were all read together.
struct Read<'a>(&'a Files);

impl Shards for Read<'_> {
    fn bytes(&self, name: ShardName) -> Result<Vec<u8>, NotRead> {
        self.0.get(&name.to_string()).cloned().ok_or(NotRead::NotThere)
    }
}

/// Opens the index of the chunks from the files of `.azlin/chunks`. No file at all is a drive without chunks.
pub(crate) fn open_index(space: SpaceId, files: &Files) -> Result<ChunkIndex, DriveError> {
    let has_parts = files.keys().any(|name| name != KEYS);
    if !has_parts {
        return Ok(ChunkIndex::of_a_new_space(space));
    }
    ChunkIndex::open(space, &Read(files)).map_err(|why| match why {
        NotOpened::Newer { .. } => DriveError::Unsupported(format!("the index of this drive: {why}")),
        NotOpened::NotRead { .. } | NotOpened::Damaged { .. } | NotOpened::OtherSpace | NotOpened::Mixed => DriveError::Corrupt {
            key: places::CHUNKS.to_string(),
            reason: why.to_string(),
        },
    })
}

impl ContentStore {
    /// The chunks of the drive with this index. `drive_key` seals what this device writes down about them.
    #[must_use]
    pub fn new(index: Arc<dyn NameIndex>, setup: ContentSetup, drive_key: &DriveKey) -> ContentStore {
        ContentStore {
            index,
            shelf: setup.shelf,
            new_files: setup.new_files,
            device: setup.device,
            folder: setup.folder,
            notes: drive_key.clone(),
            state: Mutex::new(State::default()),
            cache: Mutex::new(Cache::default()),
        }
    }

    pub(crate) const fn new_files(&self) -> NewFiles {
        self.new_files
    }

    fn places(&self) -> Result<&dyn ChunkPlaces, DriveError> {
        self.index
            .chunks()
            .ok_or_else(|| DriveError::Unsupported(String::from("files in chunks: the index of this drive keeps no places for them")))
    }

    /// The index of the chunks as this device sees it now.
    pub(crate) fn opened(&self, look: Look) -> Result<Arc<Opened>, DriveError> {
        let (here, is_first) = {
            let state = self.state();
            (state.opened.clone(), state.known.is_none())
        };
        let there = self.places()?.look(here.as_ref().map(|here| here.state.as_str()), look)?;
        match (there.files, here) {
            (None, Some(here)) => Ok(here),
            (None, None) => Err(DriveError::Protocol(String::from("the index of the chunks was not given"))),
            (Some(files), _) => {
                let opened = Arc::new(self.open(there.state, &files)?);
                self.state().opened = Some(Arc::clone(&opened));
                if is_first {
                    // The notes from the last start can have places that a cleaning has taken away since.
                    self.known(opened.keys.space(), |known| known.keep_only(&opened.index));
                }
                Ok(opened)
            }
        }
    }

    fn open(&self, state: String, files: &Files) -> Result<Opened, DriveError> {
        let note = files.get(KEYS).cloned();
        let keys = Arc::new(self.shelf.keys(note.as_deref())?);
        let index = open_index(keys.space(), files)?;
        Ok(Opened { state, note, keys, index })
    }

    /// What this device knows about the chunks of the space, read from its file the first time.
    fn known<T>(&self, space: SpaceId, ask: impl FnOnce(&mut Known) -> T) -> T {
        let mut state = self.state();
        let known = match state.known.take() {
            Some(known) if known.space() == space => known,
            Some(_) | None => Known::open(space, self.folder.as_deref(), &self.notes),
        };
        ask(state.known.insert(known))
    }

    fn trusted<T>(&self, space: SpaceId, ask: impl FnOnce(&mut Trusted) -> T) -> T {
        self.known(space, |known| ask(known.trusted()))
    }

    /// Reads the sealed bytes of a chunk at this place.
    fn sealed(&self, space: SpaceId, place: &ChunkLoc) -> Result<Vec<u8>, DriveError> {
        let start = u64::from(place.offset.get());
        self.shelf.read(space, place.pack, start..start + u64::from(place.stored_len.get()))
    }

    /// Held for a moment only, never during a request and never while the index is asked.
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn cache(&self) -> MutexGuard<'_, Cache> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A chunk as a pointer names it.
#[derive(Clone, Copy)]
struct Wanted<'a> {
    full: &'a Full,
    raw_len: ChunkLen,
}

/// The places at which chunks were opened since the last note. It belongs to one reader, so several can open chunks at the same time.
struct Seen(Trusted);

impl Seen {
    fn new(space: SpaceId) -> Seen {
        Seen(Trusted::new(space))
    }

    /// Opens a chunk that was read at this place.
    fn open(&mut self, keys: &ContentKeys, chunk: Wanted<'_>, place: &ChunkLoc, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, ChunkError> {
        self.0.open(keys.chunk(), chunk.full, place, sealed, chunk.raw_len, &Squeeze::none())
    }

    /// Tells the drive what was seen.
    fn note(self, store: &ContentStore) {
        let space = self.0.space();
        store.known(space, |known| known.has_seen(self.0.rows()));
    }
}

/// An error of `libs/content` that no user can do anything about.
fn inner(what: &str, why: impl std::fmt::Display) -> DriveError {
    DriveError::Protocol(format!("{what}: {why}"))
}

/// The time now, for the marks on packs. Only the order of days counts.
fn now() -> UnixTime {
    UnixTime::from_secs(crate::time::now_unix())
}

/// The random source of this crate for the packs.
struct Dice;

impl azlin_keys::Entropy for Dice {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), azlin_keys::EntropyError> {
        crate::crypto::random_bytes(out).map_err(|_| azlin_keys::EntropyError::Os)
    }
}
