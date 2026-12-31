//! Writes files as chunks: cuts them, stores what is new, and brings one entry that names everything.
//!
//! The entry comes last. Until then the packs lie in the storage and nobody sees the files. When another device writes an entry in the same second, only the
//! last step is done again, on top of that one.
//!
//! Some files go together: 300 photos from a camera become one entry, and small ones share their packs. When one of them was changed by somebody else
//! meanwhile, that one is refused and the others go in.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    io::{self, Read},
    sync::{
        mpsc::{self, Receiver, Sender, SyncSender},
        Arc, Mutex, PoisonError,
    },
    thread::Scope,
};

use azlin_content::{
    dedup::{Checked, Have, NotChecked, OnTop as Placed, ReadPack, Work},
    identity,
    index::{ChunkIndex, ChunkLoc, EntryAt, Objects, PackChange, PackIs, Safe},
    pack::{pack_id, AddOutcome, PackBuilder, PackGeometry, Padding, SealedPack},
    pointer::{PointerV2, TransformRef, UnknownFields},
    prune::{Room, Write},
    seal_chunk, ChunkId, ChunkLen, ChunkRef, CompressPolicy, FileSize, Full, PackClass, PackId, PackSummary,
};
use azlin_keys::{SpaceId, UnixTime};
use azul_crypto::hash::Blake3Hasher;
use zeroize::Zeroizing;

use super::{
    file::time_of,
    inner, lists,
    places::{self, Landed, Look, Note, OnTop, State, Step},
    squeeze::Squeeze,
    whole::{self, Start},
    ChunkedFile, ContentKeys, ContentStore, Dice, Opened, PackShelf, Seen, Wanted, KEYS,
};
use crate::{
    crypto::codec::{extension_of, Compression},
    encrypted::{Expect, IndexChange, IndexEntry},
    meta::Released,
    time::now_unix,
    transfer::StopReader,
    AzlinError, Ctl, DriveError, ServiceError,
};

/// So many packs go up at once, and this many more wait for their turn.
const AT_ONCE: usize = 4;
const WAIT: usize = 2;

/// An entry brings at most so many new packs, about 3.6 GB. A longer file sends the packs before it in entries of their own.
const PACKS_IN_ONE_ENTRY: usize = 900;

/// So often the entry is tried again after chunks had to be stored a second time. Each time another device has cleaned up in the same minute.
const ROUNDS: usize = 5;

/// A file is read in parts of this length.
const PART: usize = 1 << 20;

/// A pack that others have named is read only when at least this part of it is asked for. Otherwise it is faster to store the chunk again.
const WORTH_READING: u32 = 8;

/// A file on its way into the drive.
pub(crate) struct NewFile<'a> {
    pub(crate) path: &'a str,
    pub(crate) body: &'a mut (dyn Read + 'a),
    /// How long it is, when that is known.
    pub(crate) len: Option<u64>,
    pub(crate) expect: Expect,
}

/// What became of the files.
pub(crate) struct Written {
    /// One answer for each file, in their order.
    pub(crate) files: Vec<Result<IndexEntry, DriveError>>,
    pub(crate) released: Released,
}

/// A file that was cut.
struct Cut {
    size: u64,
    blake3: [u8; 32],
    transform: Option<TransformRef>,
    pieces: Vec<Piece>,
    at: u64,
}

struct Piece {
    full: Full,
    id: ChunkId,
    raw_len: ChunkLen,
}

/// A file whose chunks are stored, and that the next entry names.
struct ToLand {
    /// Which file it is.
    nth: usize,
    path: String,
    expect: Expect,
    cut: Cut,
}

impl ContentStore {
    /// Writes the files. They go into one entry. `ctl` can stop it; how far it is, the readers say.
    pub(crate) fn write(&self, files: &mut [NewFile<'_>], how: Compression, ctl: &dyn Ctl) -> Written {
        let mut answers: Vec<Option<Result<IndexEntry, DriveError>>> = files.iter().map(|_| None).collect();
        let mut released = Released::none();
        if let Err(why) = self.write_all(files, how, ctl, &mut answers, &mut released) {
            for answer in answers.iter_mut().filter(|answer| answer.is_none()) {
                *answer = Some(Err(why.clone()));
            }
        }
        let files = answers.into_iter().map(|answer| answer.unwrap_or_else(|| Err(inner("a file", "it has no answer"))));
        Written {
            files: files.collect(),
            released,
        }
    }

    /// An error is the answer for every file that has none yet.
    fn write_all(
        &self,
        files: &mut [NewFile<'_>],
        how: Compression,
        ctl: &dyn Ctl,
        answers: &mut [Option<Result<IndexEntry, DriveError>>],
        released: &mut Released,
    ) -> Result<(), DriveError> {
        let opened = self.opened(Look::Here)?;
        let space = opened.keys.space();
        let mut upload = Upload::new(self, opened, how, ctl);
        let mut ready = Vec::with_capacity(files.len());
        let sent = std::thread::scope(|scope| {
            let mut sending = Sending::new(scope, &*self.shelf, space);
            for (nth, file) in files.iter_mut().enumerate() {
                match upload.cut(file, &mut sending) {
                    Ok(cut) => ready.push(ToLand {
                        nth,
                        path: file.path.to_string(),
                        expect: file.expect.clone(),
                        cut,
                    }),
                    // This file could not be read. The others go on.
                    Err(Stops::ThisFile(why)) => {
                        if let Some(answer) = answers.get_mut(nth) {
                            *answer = Some(Err(why));
                        }
                    }
                    Err(Stops::Everything(why)) => {
                        // What is on its way arrives all the same, and the next try finds it.
                        let arrived = sending.all();
                        // drop: the first error is the answer
                        let _ = upload.take_up(arrived);
                        return Err(why);
                    }
                }
            }
            upload.end(&mut sending)
        });
        // What was stored is written down in any case, so the next try finds it.
        self.known(space, |known| known.write_down());
        sent?;
        upload.only_for(&ready);
        *released = upload.land(ready, answers)?;
        Ok(())
    }

    fn forget(&self) {
        self.state().opened = None;
    }
}

/// What an error stops.
enum Stops {
    ThisFile(DriveError),
    Everything(DriveError),
}

impl From<DriveError> for Stops {
    fn from(why: DriveError) -> Stops {
        Stops::Everything(why)
    }
}

type Stored = (PackSummary, Box<dyn Safe + Send>);

/// Sends packs on threads of their own. The first one starts them, and a single small pack goes up on the thread of the caller.
struct Sending<'scope, 'env> {
    scope: &'scope Scope<'scope, 'env>,
    shelf: &'env dyn PackShelf,
    space: SpaceId,
    way: Option<Way>,
    on_the_way: usize,
    /// How many bytes are on the way.
    bytes: u64,
    /// What has arrived and was not asked for yet.
    came: Vec<Result<Stored, DriveError>>,
}

struct Way {
    out: SyncSender<SealedPack>,
    back: Receiver<Result<Stored, DriveError>>,
}

impl<'scope, 'env> Sending<'scope, 'env> {
    fn new(scope: &'scope Scope<'scope, 'env>, shelf: &'env dyn PackShelf, space: SpaceId) -> Sending<'scope, 'env> {
        Sending {
            scope,
            shelf,
            space,
            way: None,
            on_the_way: 0,
            bytes: 0,
            came: Vec::new(),
        }
    }

    /// Waits while enough packs are on the way.
    fn give(&mut self, pack: SealedPack) -> Result<(), DriveError> {
        self.has_room(&pack)?;
        let len = pack.bytes().len() as u64;
        let (scope, shelf, space) = (self.scope, self.shelf, self.space);
        let way = self.way.get_or_insert_with(|| Way::start(scope, shelf, space));
        way.out.send(pack).map_err(|_| inner("the upload", "its threads have stopped"))?;
        self.on_the_way += 1;
        self.bytes = self.bytes.saturating_add(len);
        Ok(())
    }

    /// The last pack. Without others it needs no thread.
    fn give_last(&mut self, pack: SealedPack) -> Result<Option<Stored>, DriveError> {
        if self.way.is_some() {
            return self.give(pack).map(|()| None);
        }
        self.has_room(&pack)?;
        let proof = self.shelf.store(self.space, &pack)?;
        Ok(Some((pack.summary(), proof)))
    }

    /// Whether the plan of the account has room for the pack. A storage that is full refuses it, too, but only after all of its bytes have gone there.
    fn has_room(&mut self, pack: &SealedPack) -> Result<(), DriveError> {
        let len = pack.bytes().len() as u64;
        loop {
            match self.shelf.takes()?.room(Write::NewFile, self.bytes.saturating_add(len)) {
                Room::Enough => return Ok(()),
                Room::Full if self.on_the_way == 0 => return Err(is_full()),
                // Some of the packs on the way may be stored already, and then they were counted twice.
                Room::Full => self.wait_for_one(),
            }
        }
    }

    fn wait_for_one(&mut self) {
        match self.way.as_ref().and_then(|way| way.back.recv().ok()) {
            Some(pack) => self.has_come(pack),
            None => self.on_the_way = 0,
        }
    }

    fn has_come(&mut self, pack: Result<Stored, DriveError>) {
        self.on_the_way = self.on_the_way.saturating_sub(1);
        if let Ok((pack, _)) = &pack {
            self.bytes = self.bytes.saturating_sub(u64::from(pack.len.get()));
        }
        self.came.push(pack);
    }

    /// The packs that have arrived since the last question.
    fn arrived(&mut self) -> Vec<Result<Stored, DriveError>> {
        while let Some(pack) = self.way.as_ref().and_then(|way| way.back.try_recv().ok()) {
            self.has_come(pack);
        }
        std::mem::take(&mut self.came)
    }

    /// Waits for all that are on the way.
    fn all(&mut self) -> Vec<Result<Stored, DriveError>> {
        if let Some(Way { out, back }) = self.way.take() {
            // The threads end when no pack can come any more, and that ends the list.
            drop(out);
            back.iter().for_each(|pack| self.has_come(pack));
        }
        if self.on_the_way > 0 {
            self.on_the_way = 0;
            self.came.push(Err(inner("the upload", "a pack has no answer")));
        }
        std::mem::take(&mut self.came)
    }
}

impl Way {
    fn start<'scope, 'env>(scope: &'scope Scope<'scope, 'env>, shelf: &'env dyn PackShelf, space: SpaceId) -> Way {
        let (out, packs) = mpsc::sync_channel::<SealedPack>(WAIT);
        let (answers, back) = mpsc::channel();
        let packs = Arc::new(Mutex::new(packs));
        for _ in 0..AT_ONCE {
            let (packs, answers) = (Arc::clone(&packs), Sender::clone(&answers));
            scope.spawn(move || loop {
                let next = packs.lock().unwrap_or_else(PoisonError::into_inner).recv();
                let Ok(pack) = next else { break };
                let answer = shelf.store(space, &pack).map(|proof| (pack.summary(), proof));
                if answers.send(answer).is_err() {
                    break;
                }
            });
        }
        Way { out, back }
    }
}

/// The account is full, in the words of the storage itself.
fn is_full() -> DriveError {
    DriveError::service(ServiceError {
        status: 507,
        code: String::from("QuotaExceeded"),
        message: String::from("the storage is full"),
        azlin_error: Some(AzlinError::QuotaExceeded),
        ..ServiceError::default()
    })
}

/// Files that go into the drive together.
struct Upload<'a> {
    store: &'a ContentStore,
    how: Compression,
    ctl: &'a dyn Ctl,
    space: SpaceId,
    keys: Arc<ContentKeys>,
    opened: Arc<Opened>,
    work: Work,
    pack: Option<PackBuilder>,
    /// Where each chunk lies.
    placed: BTreeMap<ChunkId, ChunkLoc>,
    /// The chunks that have a place, or that are in a pack on its way.
    done: BTreeSet<ChunkId>,
    /// The two packs that were read last because of chunks that others have stored.
    read: VecDeque<(PackId, Vec<u8>)>,
    /// The packs of this upload.
    stored: Vec<Stored>,
}

impl<'a> Upload<'a> {
    fn new(store: &'a ContentStore, opened: Arc<Opened>, how: Compression, ctl: &'a dyn Ctl) -> Upload<'a> {
        Upload {
            store,
            how,
            ctl,
            space: opened.keys.space(),
            keys: Arc::clone(&opened.keys),
            work: Work::new(&opened.index),
            opened,
            pack: None,
            placed: BTreeMap::new(),
            done: BTreeSet::new(),
            read: VecDeque::new(),
            stored: Vec::new(),
        }
    }

    /// Reads a file to its end and stores the chunks that the drive does not have.
    fn cut(&mut self, file: &mut NewFile<'_>, sending: &mut Sending<'_, '_>) -> Result<Cut, Stops> {
        let extension = extension_of(file.path).map(str::to_ascii_lowercase);
        let extension = extension.as_deref();
        let ctl = self.ctl;
        let mut body = StopReader::new(&mut *file.body, ctl);
        let mut pieces = Vec::new();
        let mut ready = Vec::new();
        let mut stream = self.keys.chunker().stream();
        match whole::begin(&mut body, self.how, extension, file.len).map_err(Stops::ThisFile)? {
            Start::Changed(changed) => {
                let squeeze = Squeeze::of_kind(self.how, extension, changed.kind, changed.stream.len() as u64);
                for part in changed.stream.chunks(PART) {
                    stream.feed(part, &mut ready);
                    self.chunks(&mut ready, &mut pieces, &squeeze, sending)?;
                }
                stream.finish(&mut ready);
                self.chunks(&mut ready, &mut pieces, &squeeze, sending)?;
                Ok(Cut {
                    size: changed.size,
                    blake3: changed.blake3,
                    transform: Some(changed.how),
                    pieces,
                    at: now_unix(),
                })
            }
            Start::AsItIs(head) => {
                let squeeze = Squeeze::new(self.how, extension, file.len);
                let mut hash = Blake3Hasher::new();
                let mut size = 0;
                let mut part = head;
                let mut ends = false;
                while !ends || !part.is_empty() {
                    hash.update(&part);
                    size += part.len() as u64;
                    stream.feed(&part, &mut ready);
                    self.chunks(&mut ready, &mut pieces, &squeeze, sending)?;
                    if ends {
                        break;
                    }
                    ends = !next_part(&mut body, &mut part).map_err(|why| Stops::ThisFile(why.into()))?;
                }
                stream.finish(&mut ready);
                self.chunks(&mut ready, &mut pieces, &squeeze, sending)?;
                Ok(Cut {
                    size,
                    blake3: hash.snapshot(),
                    transform: None,
                    pieces,
                    at: now_unix(),
                })
            }
        }
    }

    fn chunks(
        &mut self,
        ready: &mut Vec<Zeroizing<Vec<u8>>>,
        pieces: &mut Vec<Piece>,
        squeeze: &Squeeze,
        sending: &mut Sending<'_, '_>,
    ) -> Result<(), DriveError> {
        for plain in ready.drain(..) {
            if self.ctl.cancelled() {
                return Err(DriveError::Cancelled);
            }
            pieces.push(self.chunk(&plain, squeeze, sending)?);
        }
        Ok(())
    }

    /// Finds the chunk in the drive, or puts it into a pack.
    fn chunk(&mut self, plain: &[u8], squeeze: &Squeeze, sending: &mut Sending<'_, '_>) -> Result<Piece, DriveError> {
        let (full, id) = identity(self.keys.chunk(), plain);
        let raw_len = ChunkLen::from_len(plain.len()).ok_or_else(|| inner("a chunk", "it has no length"))?;
        let piece = Piece { full, id, raw_len };
        if self.done.contains(&id) {
            return Ok(piece);
        }
        let (work, index) = (&mut self.work, &self.opened.index);
        let have = self.store.known(self.space, |known| work.look_up(index, known.trusted_about(&id), &id));
        let place = match have.map_err(|why| inner("the index of the chunks", why))? {
            Have::MineStored(place) | Have::OpenedOnce(place) => Some(place),
            Have::OnlyNamedByOthers(place) => self.is_there(&id, place, plain)?.then_some(place),
            Have::New => self.stored_before(&id)?,
        };
        match place {
            Some(place) => {
                self.placed.insert(id, place);
            }
            None => self.seal(id, plain, squeeze, sending)?,
        }
        self.done.insert(id);
        Ok(piece)
    }

    /// Whether the chunk is at the place that another device has named. This one reads the pack before it relies on that.
    fn is_there(&mut self, id: &ChunkId, place: ChunkLoc, plain: &[u8]) -> Result<bool, DriveError> {
        let len = match self.opened.index.pack(&place.pack) {
            PackIs::Live(info) => info.len.get(),
            PackIs::Retired { .. } | PackIs::Gone { .. } | PackIs::NotListed => return Ok(false),
        };
        if self.read.iter().all(|(pack, _)| *pack != place.pack) {
            if place.stored_len.get().saturating_mul(WORTH_READING) < len {
                return Ok(false);
            }
            match self.store.shelf.read(self.space, place.pack, 0..u64::from(len)) {
                Ok(bytes) => {
                    self.read.truncate(1);
                    self.read.push_front((place.pack, bytes));
                }
                // It is stored once more, and the next reader of the old place has a second one.
                Err(DriveError::NotFound { .. } | DriveError::Corrupt { .. }) => return Ok(false),
                Err(why) => return Err(why),
            }
        }
        let Some((_, bytes)) = self.read.iter().find(|(pack, _)| *pack == place.pack) else { return Ok(false) };
        let (work, index, keys) = (&mut self.work, &self.opened.index, &self.keys);
        let checked = self.store.known(self.space, |known| {
            let read = ReadPack { place, bytes };
            let checked = work.check(index, known.trusted_about(id), keys.chunk(), plain, read, &Squeeze::none());
            if checked == Ok(Checked::Right) {
                known.has_seen([(*id, place, azlin_content::dedup::How::OpenedOnce)]);
            }
            checked
        });
        match checked {
            Ok(Checked::Right) => Ok(true),
            Ok(Checked::False | Checked::CannotTell(_)) | Err(NotChecked::OtherBytes | NotChecked::NoSuchPlace) => Ok(false),
            Err(why @ (NotChecked::OtherSpace | NotChecked::NoChunk)) => Err(inner("a chunk", why)),
        }
    }

    /// Looks for the chunk in the packs of an upload that did not come to its end, and asks the storage whether it still has the pack.
    fn stored_before(&mut self, id: &ChunkId) -> Result<Option<ChunkLoc>, DriveError> {
        let Some(pack) = self.store.known(self.space, |known| known.unnamed_with(id).cloned()) else {
            return Ok(None);
        };
        let Some(line) = pack.entries.iter().find(|line| line.id == *id).copied() else { return Ok(None) };
        let place = ChunkLoc {
            pack: pack.id,
            offset: line.offset,
            stored_len: line.length,
        };
        let Some(proof) = self.store.shelf.stored_before(self.space, &pack)? else {
            self.store.known(self.space, |known| known.is_lost(&pack.id));
            return Ok(None);
        };
        self.has_stored(&pack, &*proof)?;
        // The files of today need only some of its chunks. The others are named when they are found.
        for line in pack.entries.iter().filter(|line| line.id != *id && !self.done.contains(&line.id)) {
            self.work.not_needed(&line.id);
        }
        self.stored.push((pack, proof));
        Ok(Some(place))
    }

    fn has_stored(&mut self, pack: &PackSummary, proof: &dyn Safe) -> Result<(), DriveError> {
        let work = &mut self.work;
        let stored = self.store.known(self.space, |known| work.stored(known.trusted_to_enter(), pack.clone(), proof));
        stored.map_err(|why| inner("a pack", why))
    }

    /// Seals a chunk into the open pack. A full pack goes on its way.
    fn seal(&mut self, id: ChunkId, plain: &[u8], squeeze: &Squeeze, sending: &mut Sending<'_, '_>) -> Result<(), DriveError> {
        let (_, sealed) = seal_chunk(&self.space, self.keys.chunk(), plain, squeeze, CompressPolicy::plan()).map_err(|why| inner("a chunk", why))?;
        // The second time the pack is empty.
        for _ in 0..2 {
            let mut pack = match self.pack.take() {
                Some(pack) => pack,
                None => PackBuilder::new(self.space, PackClass::Content, self.keys.newest()?, PackGeometry::DEFAULT, Padding::default()),
            };
            match pack.add(id, &sealed).map_err(|why| inner("a pack", why))? {
                AddOutcome::Fits => {
                    self.pack = Some(pack);
                    return Ok(());
                }
                AddOutcome::Full => {
                    let pack = pack.finish(false, &mut Dice).map_err(|why| inner("a pack", why))?;
                    self.is_placed(&pack);
                    sending.give(pack)?;
                    self.take_up(sending.arrived())?;
                }
                AddOutcome::TooBigForAnyPack => break,
            }
        }
        Err(inner("a chunk", "it fits into no pack"))
    }

    fn is_placed(&mut self, pack: &SealedPack) {
        for line in pack.entries() {
            let place = ChunkLoc {
                pack: pack.id(),
                offset: line.offset,
                stored_len: line.length,
            };
            self.placed.insert(line.id, place);
        }
    }

    /// Takes up what has arrived. All of it is written down before an error ends the upload.
    fn take_up(&mut self, arrived: Vec<Result<Stored, DriveError>>) -> Result<(), DriveError> {
        let mut first = Ok(());
        for pack in arrived {
            match pack {
                Ok((pack, proof)) => {
                    self.store.known(self.space, |known| known.has_stored(&pack));
                    self.has_stored(&pack, &*proof)?;
                    self.stored.push((pack, proof));
                }
                Err(why) => first = first.and(Err(why)),
            }
        }
        first
    }

    /// Sends the last pack and waits for all.
    fn end(&mut self, sending: &mut Sending<'_, '_>) -> Result<(), DriveError> {
        let last = match self.pack.take() {
            Some(pack) if !pack.is_empty() => {
                let pack = pack.finish(true, &mut Dice).map_err(|why| inner("a pack", why))?;
                self.is_placed(&pack);
                sending.give_last(pack)
            }
            Some(_) | None => Ok(None),
        };
        let arrived = sending.all();
        self.take_up(arrived)?;
        match last? {
            Some(alone) => self.take_up(vec![Ok(alone)]),
            None => Ok(()),
        }
    }

    /// The work brings only what these files need. The chunks of a file that was refused count no more.
    fn only_for(&mut self, files: &[ToLand]) {
        let needed: BTreeSet<ChunkId> = files.iter().flat_map(|file| file.cut.pieces.iter().map(|piece| piece.id)).collect();
        for id in self.done.iter().filter(|id| !needed.contains(id)) {
            self.work.not_needed(id);
        }
        self.done = needed;
    }

    /// Brings the entry that names the files, and gives each its answer.
    fn land(&mut self, mut files: Vec<ToLand>, answers: &mut [Option<Result<IndexEntry, DriveError>>]) -> Result<Released, DriveError> {
        if files.is_empty() {
            return Ok(Released::none());
        }
        self.packs_ahead()?;
        let mut rounds = 0;
        while !files.is_empty() {
            let mut notes = Vec::new();
            let mut entries = Vec::with_capacity(files.len());
            for file in &files {
                entries.push(self.entry(&file.cut, &mut notes)?);
            }
            let puts = files.iter().zip(&entries).map(|(file, entry)| IndexChange::Put {
                path: file.path.clone(),
                entry: entry.clone(),
                expect: file.expect.clone(),
            });
            let landed = self.put_on_top(puts.collect(), notes);
            let has_landed = |files: &[ToLand], answers: &mut [Option<Result<IndexEntry, DriveError>>]| {
                for (file, entry) in files.iter().zip(&entries) {
                    if let Some(answer) = answers.get_mut(file.nth) {
                        *answer = Some(Ok(entry.clone()));
                    }
                }
            };
            match landed {
                Ok(Lands::Done(released)) => {
                    has_landed(&files, answers);
                    return Ok(released);
                }
                Ok(Lands::After { check, store }) => {
                    rounds += 1;
                    if rounds > ROUNDS {
                        return Err(DriveError::Transport(String::from(
                            "the files of this drive are being put together anew by another device: try again in some minutes",
                        )));
                    }
                    self.again(check, store, &files)?;
                }
                Err(why) => {
                    // An answer can get lost on its way, and the entry is there.
                    if self.is_named(&files, &entries, &why)? {
                        has_landed(&files, answers);
                        return Ok(Released::none());
                    }
                    let DriveError::Conflict { key } = &why else { return Err(why) };
                    let before = files.len();
                    files.retain(|file| {
                        if file.path != *key {
                            return true;
                        }
                        if let Some(answer) = answers.get_mut(file.nth) {
                            *answer = Some(Err(why.clone()));
                        }
                        false
                    });
                    if files.len() == before {
                        return Err(why);
                    }
                    self.only_for(&files);
                }
            }
        }
        Ok(Released::none())
    }

    /// Whether the drive names the files all the same. They come in one entry, so one of them is enough.
    fn is_named(&self, files: &[ToLand], entries: &[IndexEntry], why: &DriveError) -> Result<bool, DriveError> {
        let nth = match why {
            DriveError::Conflict { key } => files.iter().position(|file| file.path == *key),
            _ => Some(0),
        };
        let Some((file, entry)) = nth.and_then(|nth| files.get(nth).zip(entries.get(nth))) else { return Ok(false) };
        // Its own state is not certain any more, whatever the answer is.
        self.store.forget();
        match self.store.index.get_fresh(&file.path) {
            Ok(there) => Ok(there.is_some_and(|there| there.object_id() == entry.object_id())),
            // It cannot be asked, so the first error stands.
            Err(_) => Ok(false),
        }
    }

    fn entry(&self, cut: &Cut, notes: &mut Vec<Note>) -> Result<IndexEntry, DriveError> {
        let mut chunks = Vec::with_capacity(cut.pieces.len());
        for piece in &cut.pieces {
            let place = self.placed.get(&piece.id).ok_or_else(|| inner("a chunk", "it has no place"))?;
            chunks.push(ChunkRef {
                full: piece.full.duplicate(),
                raw_len: piece.raw_len,
                pack: place.pack,
                offset: place.offset,
                stored_len: place.stored_len,
            });
        }
        let (chunks, list) = lists::written(chunks, self.space)?;
        notes.extend(list);
        let pointer = PointerV2 {
            size: FileSize::new(cut.size),
            mtime: time_of(cut.at),
            mode: 0o644,
            blake3: cut.blake3,
            transform: cut.transform.clone(),
            chunks,
            author_device: self.store.device,
            previews: Vec::new(),
            streams: Vec::new(),
            xattrs: Vec::new(),
            labels: Vec::new(),
            derived: Vec::new(),
            created_at: UnixTime::from_secs(cut.at),
            unknown: UnknownFields::none(),
            crit: Vec::new(),
        };
        Ok(IndexEntry::of_chunks(Arc::new(ChunkedFile::new(pointer)?)))
    }

    /// Writes one entry with the changes and with what the work brings.
    fn put_on_top(&mut self, changes: Vec<IndexChange>, notes: Vec<Note>) -> Result<Lands, DriveError> {
        let mut top = Top::new(self.store, Arc::clone(&self.opened), &mut self.work, notes);
        let landed = self.store.places()?.apply_with(changes, &mut top)?;
        let Top { opened, brings, again, .. } = top;
        self.opened = opened;
        match (landed, again) {
            (Landed::NotYet, Some((check, store))) => Ok(Lands::After { check, store }),
            (Landed::NotYet, None) => Err(inner("the entry", "it was not written, and nobody said why")),
            (Landed::Done { released, state }, _) => {
                self.has_landed(brings, state)?;
                Ok(Lands::Done(released))
            }
        }
    }

    fn has_landed(&mut self, brings: Option<Brings>, state: String) -> Result<(), DriveError> {
        if let Some(brings) = brings {
            let named: Vec<PackId> = brings.change.needs.iter().map(pack_id).collect();
            self.store.known(self.space, |known| {
                known.are_settled(named);
                known.write_down();
            });
            let (note, keys) = match brings.note {
                Some(note) => {
                    let keys = Arc::new(self.store.shelf.keys(Some(&note))?);
                    (Some(note), keys)
                }
                None => (self.opened.note.clone(), Arc::clone(&self.opened.keys)),
            };
            self.opened = Arc::new(Opened {
                state,
                note,
                keys,
                index: brings.index,
            });
        }
        self.store.state().opened = Some(Arc::clone(&self.opened));
        Ok(())
    }

    /// The first packs of a very long upload go in entries of their own, so that no entry gets too long. They come right before the entry of the files: until
    /// then no file needs them, and a cleaning in between would take them out again.
    fn packs_ahead(&mut self) -> Result<(), DriveError> {
        let ahead = self.stored.len().saturating_sub(1) / PACKS_IN_ONE_ENTRY;
        for group in 0..ahead {
            let from = group * PACKS_IN_ONE_ENTRY;
            let mut work = Work::new(&self.opened.index);
            for (pack, proof) in self.stored.iter().skip(from).take(PACKS_IN_ONE_ENTRY) {
                let stored = self.store.known(self.space, |known| work.stored(known.trusted_to_enter(), pack.clone(), &**proof));
                stored.map_err(|why| inner("a pack", why))?;
            }
            let files = std::mem::replace(&mut self.work, work);
            let landed = self.put_on_top(Vec::new(), Vec::new());
            self.work = files;
            match landed? {
                Lands::Done(_) => {}
                Lands::After { .. } => return Err(inner("a pack", "it is not in the storage any more")),
            }
        }
        Ok(())
    }

    /// Another device has cleaned up in the meantime. The chunks are looked at where they are now, and those that are nowhere are stored again.
    fn again(&mut self, check: BTreeMap<ChunkId, ChunkLoc>, store: BTreeSet<ChunkId>, files: &[ToLand]) -> Result<(), DriveError> {
        let mut pieces: BTreeMap<ChunkId, Wanted<'_>> = BTreeMap::new();
        for piece in files.iter().flat_map(|file| &file.cut.pieces) {
            if check.contains_key(&piece.id) || store.contains(&piece.id) {
                let wanted = Wanted {
                    full: &piece.full,
                    raw_len: piece.raw_len,
                };
                pieces.insert(piece.id, wanted);
            }
        }
        let keys = Arc::clone(&self.keys);
        let mut nowhere = store;
        let mut seen = Seen::new(self.space);
        for (id, place) in check {
            let Some(wanted) = pieces.get(&id) else {
                self.work.not_needed(&id);
                continue;
            };
            let opens = match self.store.sealed(self.space, &place) {
                Ok(sealed) => seen.open(&keys, *wanted, &place, &sealed).is_ok(),
                Err(DriveError::NotFound { .. } | DriveError::Corrupt { .. }) => false,
                Err(why) => return Err(why),
            };
            if opens {
                self.placed.insert(id, place);
            } else {
                nowhere.insert(id);
            }
        }
        seen.note(self.store);
        let squeeze = Squeeze::new(self.how, None, None);
        let (space, store) = (self.space, self.store);
        std::thread::scope(|scope| {
            let mut sending = Sending::new(scope, &*store.shelf, space);
            for id in nowhere {
                let Some(wanted) = pieces.get(&id) else {
                    self.work.not_needed(&id);
                    continue;
                };
                // In a bucket a pack stays for two weeks after it was taken out, so the old place can still be read. An Azlin storage deletes it at once.
                let place = self.placed.get(&id).copied().ok_or_else(|| inner("a chunk", "it has no place"))?;
                let sealed = store.sealed(space, &place).map_err(|why| match why {
                    DriveError::NotFound { .. } => DriveError::Transport(String::from(
                        "another device has just cleared away a part that this file shares with a deleted one: send the file again",
                    )),
                    other => other,
                })?;
                let plain = Seen::new(space).open(&keys, *wanted, &place, &sealed).map_err(|why| inner("a chunk", why))?;
                self.seal(id, &plain, &squeeze, &mut sending)?;
            }
            self.end(&mut sending)
        })
    }
}

/// What became of an entry.
enum Lands {
    Done(Released),
    /// These chunks come first.
    After {
        check: BTreeMap<ChunkId, ChunkLoc>,
        store: BTreeSet<ChunkId>,
    },
}

/// What an entry brings for the chunks.
struct Brings {
    index: ChunkIndex,
    change: PackChange,
    /// The new note with the keys.
    note: Option<Vec<u8>>,
}

/// Puts the work of an upload on top of whatever the drive has.
struct Top<'a> {
    store: &'a ContentStore,
    opened: Arc<Opened>,
    work: &'a mut Work,
    /// The chunk lists of long files.
    lists: Vec<Note>,
    brings: Option<Brings>,
    again: Option<(BTreeMap<ChunkId, ChunkLoc>, BTreeSet<ChunkId>)>,
}

impl<'a> Top<'a> {
    fn new(store: &'a ContentStore, opened: Arc<Opened>, work: &'a mut Work, lists: Vec<Note>) -> Top<'a> {
        Top {
            store,
            opened,
            work,
            lists,
            brings: None,
            again: None,
        }
    }
}

impl OnTop for Top<'_> {
    fn knows(&self) -> Option<&str> {
        Some(&self.opened.state)
    }

    fn on_top_of(&mut self, there: State, at: EntryAt) -> Result<Step, DriveError> {
        self.brings = None;
        self.again = None;
        if let Some(files) = there.files {
            let opened = self.store.open(there.state, &files)?;
            if !opened.keys.are_for_the_same_chunks(&self.opened.keys) {
                return Err(inner("the keys for the chunks of this drive", "they are others than a minute ago"));
            }
            self.opened = Arc::new(opened);
        }
        let space = self.opened.keys.space();
        let (work, index) = (&mut *self.work, &self.opened.index);
        let placed = self.store.trusted(space, |trusted| work.on_top_of(index, trusted, at));
        let (index, change, falsely) = match placed.map_err(|why| inner("the index of the chunks", why))? {
            Placed::Ready { index, change, falsely } => (index, change, falsely),
            Placed::NotYet { check, store } => {
                self.again = Some((check, store));
                return Ok(Step::Later);
            }
        };
        self.store.shelf.goes_with_the_entry(&change)?;
        let mut notes = self.lists.clone();
        if !change.is_empty() || !falsely.is_empty() {
            let brings = bring(self.store, &self.opened, *index, change, &mut notes)?;
            self.brings = Some(brings);
        }
        Ok(Step::Write(notes))
    }
}

/// The files that an entry with these objects of the index writes.
pub(super) fn notes_of(objects: &Objects) -> Vec<Note> {
    let written = objects.write.iter().map(|(name, bytes)| (name, Some(bytes.clone())));
    let gone = objects.gone.iter().map(|name| (name, None));
    let notes = written.chain(gone).map(|(name, bytes)| Note {
        path: places::in_chunks(&name.to_string()),
        bytes,
    });
    notes.collect()
}

fn bring(store: &ContentStore, opened: &Opened, index: ChunkIndex, change: PackChange, notes: &mut Vec<Note>) -> Result<Brings, DriveError> {
    let entry = index.for_entry().map_err(|why| inner("the index of the chunks", why))?;
    notes.extend(notes_of(entry.objects()));
    let note = store.shelf.note(opened.note.as_deref())?;
    if let Some(note) = &note {
        notes.push(Note {
            path: places::in_chunks(KEYS),
            bytes: Some(note.clone()),
        });
    }
    Ok(Brings {
        index: entry.is_head(),
        change,
        note,
    })
}

/// Reads the next part of a file. `false` when it was the last one.
fn next_part(body: &mut dyn Read, part: &mut Zeroizing<Vec<u8>>) -> io::Result<bool> {
    if part.capacity() < PART {
        // A buffer that grows leaves the bytes of the file behind in freed memory.
        *part = Zeroizing::new(Vec::with_capacity(PART));
    }
    part.resize(PART, 0);
    let mut len = 0;
    while let Some(room) = part.get_mut(len..).filter(|room| !room.is_empty()) {
        match body.read(room) {
            Ok(0) => {
                part.truncate(len);
                return Ok(false);
            }
            Ok(read) => len += read,
            Err(why) if why.kind() == io::ErrorKind::Interrupted => {}
            Err(why) => return Err(why),
        }
    }
    Ok(true)
}

#[cfg(test)]
#[path = "up_test.rs"]
mod tests;
