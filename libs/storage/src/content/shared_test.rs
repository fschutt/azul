//! What the tests of the chunks have in common: a bucket that counts and that can be made to fail, computers on one drive, and an account with a plan.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};

use azlin_content::{
    dedup::Trusted,
    index::{EntryAt, NotRead, PackChange, Safe},
    pack::{pack_id, SealKey, SealedPack},
    pointer::{PointerV2, INLINE_MAX_CHUNKS},
    prune::{Became, Listed, LiveChunks, Needs, Report, Stamps, Takes},
    FileSize, KChunk, PackId, PackLen, PackName, PackSummary,
};
use azlin_keys::{DeviceId, Epoch, Secret, SpaceId, UnixTime};
use azul_crypto::hash::Blake3Hasher;

use super::{
    clean::{clean, Cleaned, Go, Ground, Round},
    lists, open_index,
    own::{is_pack, OwnShelf},
    places::{Files, Landed, Look, Note, OnTop, State, Step},
    ChunkedFile, ContentKeys, ContentSetup, ContentStore, Judges, NewFiles, Opened, PackShelf, KEYS,
};
use crate::{
    crypto::DriveKey,
    encrypted::{EncryptedDrive, Expect, IndexChange, IndexEntry, NameIndex},
    meta::{Bucket, DriveBucket, MemoryBucket, MetaError, MetaIndex, MetaRepo, RepoOptions},
    AzlinError, ByteRange, Drive, DriveError, ListPage, ListRequest, ObjectInfo, Precondition, ServiceError,
};

/// The time at which each test begins, in seconds since 1970.
pub(crate) const START: u64 = 1_800_000_000;
pub(crate) const DAY: u64 = 86_400;
pub(crate) const MIB: usize = 1 << 20;

/// Bytes that no program makes smaller. The same seed gives the same ones.
pub(crate) fn noise(seed: u64, len: usize) -> Vec<u8> {
    let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x5851_f42d_4c95_7f2d;
    let mut bytes = Vec::with_capacity(len + 8);
    while bytes.len() < len {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut word = state;
        word = (word ^ (word >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        word = (word ^ (word >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        bytes.extend_from_slice(&(word ^ (word >> 31)).to_le_bytes());
    }
    bytes.truncate(len);
    bytes
}

/// The connection is gone.
pub(crate) fn offline() -> DriveError {
    DriveError::Transport(String::from("no connection to the storage"))
}

/// The answer of a storage without room.
pub(crate) fn full() -> DriveError {
    DriveError::service(ServiceError {
        status: 507,
        code: String::from("QuotaExceeded"),
        message: String::from("the storage is full"),
        azlin_error: Some(AzlinError::QuotaExceeded),
        ..ServiceError::default()
    })
}

/// Says whether a pack is taken. The number is how many were taken before it.
type Door = Box<dyn FnMut(usize) -> Result<(), DriveError> + Send>;

/// A bucket in memory that writes down what happens to the packs. It says since when an object is there, by a clock of its own.
pub(crate) struct Shop {
    pub(crate) inner: MemoryBucket,
    clock: Arc<AtomicU64>,
    since: Mutex<BTreeMap<String, u64>>,
    stored: Mutex<Vec<String>>,
    read: Mutex<Vec<(String, u64)>>,
    door: Mutex<Option<Door>>,
}

impl Shop {
    fn new(clock: Arc<AtomicU64>) -> Shop {
        Shop {
            inner: MemoryBucket::new(),
            clock,
            since: Mutex::default(),
            stored: Mutex::default(),
            read: Mutex::default(),
            door: Mutex::default(),
        }
    }

    /// The names of the packs that were stored, in that order.
    pub(crate) fn stored(&self) -> Vec<String> {
        self.stored.lock().unwrap().clone()
    }

    /// How many bytes of packs were read so far.
    pub(crate) fn bytes_read(&self) -> u64 {
        self.read.lock().unwrap().iter().map(|(_, len)| len).sum()
    }

    /// The packs that lie there now, and how long they are.
    pub(crate) fn packs(&self) -> BTreeMap<String, usize> {
        let objects = self.inner.objects().into_iter();
        objects.filter(|(key, _)| is_pack(key)).map(|(key, bytes)| (key, bytes.len())).collect()
    }

    pub(crate) fn bytes_of_packs(&self) -> usize {
        self.packs().values().sum()
    }

    pub(crate) fn set_door(&self, door: impl FnMut(usize) -> Result<(), DriveError> + Send + 'static) {
        *self.door.lock().unwrap() = Some(Box::new(door));
    }

    pub(crate) fn open_door(&self) {
        *self.door.lock().unwrap() = None;
    }

    /// Damages one byte in the middle of a pack.
    pub(crate) fn damage(&self, key: &str) {
        let mut bytes = Drive::get(&self.inner, key).unwrap();
        let middle = bytes.len() / 2;
        bytes[middle] ^= 1;
        self.inner.overwrite(key, &bytes);
    }

    fn dated(&self, info: ObjectInfo) -> ObjectInfo {
        let modified = self.since.lock().unwrap().get(&info.key).copied();
        ObjectInfo { modified, ..info }
    }

    fn date(&self, key: &str) {
        let now = self.clock.load(Ordering::SeqCst);
        self.since.lock().unwrap().insert(key.to_string(), now);
    }
}

impl Drive for Shop {
    fn list(&self, request: &ListRequest) -> Result<ListPage, DriveError> {
        let mut page = Drive::list(&self.inner, request)?;
        page.objects = page.objects.into_iter().map(|info| self.dated(info)).collect();
        Ok(page)
    }

    fn get(&self, key: &str) -> Result<Vec<u8>, DriveError> {
        Drive::get(&self.inner, key)
    }

    fn get_range(&self, key: &str, range: ByteRange) -> Result<Vec<u8>, DriveError> {
        let bytes = Drive::get_range(&self.inner, key, range)?;
        if is_pack(key) {
            self.read.lock().unwrap().push((key.to_string(), bytes.len() as u64));
        }
        Ok(bytes)
    }

    fn put(&self, key: &str, bytes: &[u8]) -> Result<(), DriveError> {
        if is_pack(key) {
            // Packs come from some threads at once, and the door counts them.
            let mut stored = self.stored.lock().unwrap();
            if let Some(door) = &mut *self.door.lock().unwrap() {
                door(stored.len())?;
            }
            stored.push(key.to_string());
        }
        self.date(key);
        Drive::put(&self.inner, key, bytes)
    }

    fn delete(&self, key: &str) -> Result<(), DriveError> {
        Drive::delete(&self.inner, key)
    }

    fn head(&self, key: &str) -> Result<ObjectInfo, DriveError> {
        Drive::head(&self.inner, key).map(|info| self.dated(info))
    }

    fn put_if(&self, key: &str, bytes: &[u8], condition: &Precondition) -> Result<Option<String>, DriveError> {
        let tag = Drive::put_if(&self.inner, key, bytes, condition)?;
        self.date(key);
        Ok(tag)
    }
}

pub(crate) type Computer = EncryptedDrive<Arc<dyn Drive>>;
pub(crate) type Repo = MetaRepo<DriveBucket<Arc<dyn Drive>>, DriveKey>;

/// One drive and its bucket. The key is always the same, so a test cuts its files at the same places each time.
pub(crate) struct Lab {
    pub(crate) shop: Arc<Shop>,
    pub(crate) key: DriveKey,
    clock: Arc<AtomicU64>,
}

impl Lab {
    pub(crate) fn new() -> Lab {
        let clock = Arc::new(AtomicU64::new(START));
        Lab {
            shop: Arc::new(Shop::new(Arc::clone(&clock))),
            key: DriveKey::from_bytes([7; 32]),
            clock,
        }
    }

    /// It is so many days after the start of the test, for everybody.
    pub(crate) fn day(&self, day: u64) {
        self.clock.store(START + day * DAY, Ordering::SeqCst);
    }

    pub(crate) fn now(&self) -> u64 {
        self.clock.load(Ordering::SeqCst)
    }

    /// The same drive a second time, as it is now: what one writes there, the other does not see.
    pub(crate) fn copied(&self) -> Lab {
        let copy = Lab::new();
        copy.clock.store(self.now(), Ordering::SeqCst);
        for (key, bytes) in self.shop.inner.objects() {
            copy.shop.inner.overwrite(&key, &bytes);
            copy.shop.date(&key);
        }
        copy
    }

    pub(crate) fn bucket(&self) -> Arc<dyn Drive> {
        Arc::<Shop>::clone(&self.shop)
    }

    pub(crate) fn repo(&self, name: &str) -> Repo {
        let bucket = || DriveBucket::new(self.bucket());
        let opened = match MetaRepo::open_with(bucket(), self.key.clone(), name, name, &RepoOptions::default()) {
            Err(MetaError::NoRepository) => MetaRepo::create(bucket(), self.key.clone(), name, name),
            other => other,
        };
        let clock = Arc::clone(&self.clock);
        opened.unwrap().with_clock(move || clock.load(Ordering::SeqCst))
    }

    pub(crate) fn own_shelf(&self) -> Arc<dyn PackShelf> {
        Arc::new(OwnShelf::new(self.bucket(), self.key.clone()))
    }

    /// A computer that writes its files as chunks into the bucket.
    pub(crate) fn computer(&self, name: &str) -> Computer {
        self.computer_with(name, NewFiles::Chunks, None, self.own_shelf())
    }

    /// The same with a folder on its disk, in which it writes down what it learns.
    pub(crate) fn computer_in(&self, name: &str, folder: &Path) -> Computer {
        self.computer_with(name, NewFiles::Chunks, Some(folder), self.own_shelf())
    }

    pub(crate) fn computer_with(&self, name: &str, new_files: NewFiles, folder: Option<&Path>, shelf: Arc<dyn PackShelf>) -> Computer {
        // Every question goes to the bucket, so no test waits for a clock.
        let index: Arc<dyn NameIndex> = Arc::new(MetaIndex::new(self.repo(name)).with_poll_every(0));
        EncryptedDrive::new(self.bucket(), self.key.clone(), index).with_content(ContentSetup {
            shelf,
            new_files,
            device: device(name),
            folder: folder.map(Path::to_path_buf),
        })
    }
}

fn device(name: &str) -> DeviceId {
    let mut id = [0; 16];
    for (to, from) in id.iter_mut().zip(name.bytes()) {
        *to = from;
    }
    DeviceId::from_bytes(id)
}

pub(crate) fn store_of(computer: &Computer) -> &ContentStore {
    computer.writes_chunks().expect("a drive with chunks")
}

/// The files of the index of the chunks, as the drive has them now.
pub(crate) fn chunk_files(computer: &Computer) -> Files {
    let places = computer.index().chunks().unwrap();
    places.look(None, Look::Fresh).unwrap().files.unwrap()
}

/// The number of the newest entry of the drive.
pub(crate) fn newest_entry(computer: &Computer) -> EntryAt {
    /// Looks at the number of the next entry and writes nothing.
    struct Peek(Option<EntryAt>);
    impl OnTop for Peek {
        fn knows(&self) -> Option<&str> {
            None
        }
        fn on_top_of(&mut self, _there: State, at: EntryAt) -> Result<Step, DriveError> {
            self.0 = Some(at);
            Ok(Step::Later)
        }
    }
    let mut peek = Peek(None);
    computer.index().chunks().unwrap().apply_with(Vec::new(), &mut peek).unwrap();
    EntryAt::new(peek.0.expect("a number").get() - 1).expect("a drive with an entry")
}

/// What the files at `paths` need.
pub(crate) fn needs_of(computer: &Computer, paths: &[&str]) -> Vec<Needs> {
    let needs = paths.iter().map(|path| {
        let file = Arc::clone(computer.entry(path).unwrap().chunks().expect("a file in chunks"));
        let chunks = store_of(computer).chunks_of(path, &file).unwrap();
        let version = azlin_content::pointer::Decoded::Current(Box::new(file.pointer().duplicate()));
        Needs::of(&version, Some(&chunks)).or_else(|_| Needs::of(&version, None)).unwrap()
    });
    needs.collect()
}

/// The drive below a cleaning in a test.
pub(crate) struct Floor<'a> {
    pub(crate) computer: &'a Computer,
    pub(crate) go: Go,
    /// Happens before the next entry of the cleaning.
    pub(crate) first: Option<Box<dyn FnOnce() + 'a>>,
}

impl Ground for Floor<'_> {
    fn write(&mut self, top: &mut dyn OnTop) -> Result<Landed, DriveError> {
        if let Some(first) = self.first.take() {
            first();
        }
        self.computer.index().chunks().unwrap().apply_with(Vec::new(), top)
    }

    fn may_delete(&mut self) -> Result<Go, DriveError> {
        Ok(self.go)
    }
}

/// When packs were taken out, for every entry the same.
pub(crate) struct Out(pub(crate) Option<u64>);

impl Stamps for Out {
    fn stored(&self, _entry: EntryAt) -> Result<UnixTime, NotRead> {
        self.0.map(UnixTime::from_secs).ok_or(NotRead::NotKnown)
    }
}

/// A cleaning that keeps the files at `paths` as they are now, as if every older version was out of its time.
pub(crate) fn clean_on(floor: &mut Floor<'_>, shelf: &dyn PackShelf, now: u64, out: &Out, paths: &[&str]) -> Result<Cleaned, DriveError> {
    let computer = floor.computer;
    let State { state, files } = computer.index().chunks().unwrap().look(None, Look::Fresh)?;
    let files = files.expect("the files of the index");
    let note = files.get(KEYS).cloned();
    let keys = Arc::new(shelf.keys(note.as_deref())?);
    let space = keys.space();
    let index = open_index(space, &files)?;
    let opened = Arc::new(Opened { state, note, keys, index });
    let head = newest_entry(computer);
    let live = if paths.is_empty() {
        LiveChunks::of_no_files(space, head)
    } else {
        LiveChunks::of(space, head, needs_of(computer, paths).into_iter().map(Ok::<Needs, DriveError>))?
    };
    let trusted = Trusted::new(space);
    let round = Round {
        shelf,
        live,
        now: UnixTime::from_secs(now),
        stamps: out,
        held: BTreeSet::new(),
        trusted: &trusted,
        lists: computer.index().chunks().unwrap().lists()?,
    };
    clean(opened, round, floor)
}

/// [`clean_on`] for a test in which nothing comes in between.
pub(crate) fn clean_with(computer: &Computer, shelf: &dyn PackShelf, now: u64, out: &Out, paths: &[&str]) -> Report {
    let mut floor = Floor {
        computer,
        go: Go::On,
        first: None,
    };
    match clean_on(&mut floor, shelf, now, out, paths).unwrap() {
        Cleaned::Done(report) => report,
        other => panic!("the cleaning did not come to its end: {other:?}"),
    }
}

/// Puts a file into the drive whose pointer the test has made.
pub(crate) fn put_pointer(computer: &Computer, path: &str, pointer: PointerV2, list: Option<Note>) {
    struct Brings(Option<Note>);
    impl OnTop for Brings {
        fn knows(&self) -> Option<&str> {
            None
        }
        fn on_top_of(&mut self, _there: State, _at: EntryAt) -> Result<Step, DriveError> {
            Ok(Step::Write(self.0.iter().cloned().collect()))
        }
    }
    let change = IndexChange::Put {
        path: path.to_string(),
        entry: IndexEntry::of_chunks(Arc::new(ChunkedFile::new(pointer).unwrap())),
        expect: Expect::Any,
    };
    let landed = computer.index().chunks().unwrap().apply_with(vec![change], &mut Brings(list)).unwrap();
    assert!(matches!(landed, Landed::Done { .. }));
}

/// A film with more than 1,024 chunks, so it has a list of its own. A real one is longer than 1 GB. The chunks of this one are the three short files `0.bin`,
/// `1.bin` and `2.bin`, again and again.
pub(crate) fn put_long_film(computer: &Computer, path: &str) -> Vec<u8> {
    let parts: Vec<Vec<u8>> = [(0, 1_000), (1, 1_001), (2, 1_002)].into_iter().map(|(seed, len)| noise(seed, len)).collect();
    let mut refs = Vec::new();
    for (nth, part) in parts.iter().enumerate() {
        let path = format!("{nth}.bin");
        computer.put(&path, part).unwrap();
        let file = Arc::clone(computer.entry(&path).unwrap().chunks().unwrap());
        refs.extend(store_of(computer).chunks_of(&path, &file).unwrap());
    }
    assert_eq!(refs.len(), 3);
    let (mut chunks, mut film) = (Vec::new(), Vec::new());
    for nth in 0..INLINE_MAX_CHUNKS as usize + 500 {
        chunks.push(refs[nth % 3].duplicate());
        film.extend_from_slice(&parts[nth % 3]);
    }
    let space = store_of(computer).opened(Look::Fresh).unwrap().keys.space();
    let (chunks, list) = lists::written(chunks, space).unwrap();
    assert!(list.is_some(), "a list beside the pointer");
    let mut hash = Blake3Hasher::new();
    hash.update(&film);
    let mut pointer = computer.entry("0.bin").unwrap().chunks().unwrap().pointer().duplicate();
    pointer.size = FileSize::new(film.len() as u64);
    pointer.blake3 = hash.snapshot();
    pointer.chunks = chunks;
    put_pointer(computer, path, pointer, list);
    film
}

/// The storage of a space in an account with a plan. It counts every byte, it judges an order to delete itself, and what it deletes is gone at once.
pub(crate) struct Account {
    most: u64,
    state: Mutex<Stored>,
}

#[derive(Default)]
struct Stored {
    packs: BTreeMap<PackId, (PackName, Vec<u8>)>,
    /// The packs that the head needs.
    needed: BTreeSet<PackId>,
    /// How many packs were stored.
    came: usize,
}

struct InTheAccount(PackId);

impl Safe for InTheAccount {
    fn space(&self) -> SpaceId {
        Account::SPACE
    }

    fn pack(&self) -> PackId {
        self.0
    }
}

impl Account {
    pub(crate) const SPACE: SpaceId = SpaceId::from_bytes([9; 16]);

    pub(crate) fn with_plan(most: usize) -> Arc<Account> {
        Arc::new(Account {
            most: most as u64,
            state: Mutex::default(),
        })
    }

    pub(crate) fn used(&self) -> u64 {
        self.state.lock().unwrap().used()
    }

    pub(crate) fn packs(&self) -> BTreeSet<PackId> {
        self.state.lock().unwrap().packs.keys().copied().collect()
    }

    pub(crate) fn needed(&self) -> BTreeSet<PackId> {
        self.state.lock().unwrap().needed.clone()
    }

    /// How many packs were stored so far, deleted ones included.
    pub(crate) fn came(&self) -> usize {
        self.state.lock().unwrap().came
    }

    /// A storage that has lost a pack.
    pub(crate) fn lose(&self, id: &PackId) {
        self.state.lock().unwrap().packs.remove(id).unwrap();
    }
}

impl Stored {
    fn used(&self) -> u64 {
        self.packs.values().map(|(_, bytes)| bytes.len() as u64).sum()
    }
}

impl PackShelf for Account {
    fn keys(&self, _note: Option<&[u8]>) -> Result<ContentKeys, DriveError> {
        let seal = SealKey {
            epoch: Epoch::FIRST,
            key: Secret::from_bytes([2; 32]),
        };
        ContentKeys::new(Account::SPACE, KChunk::from_secret(Secret::from_bytes([1; 32])), vec![seal])
    }

    fn note(&self, _there: Option<&[u8]>) -> Result<Option<Vec<u8>>, DriveError> {
        Ok(None)
    }

    fn store(&self, space: SpaceId, pack: &SealedPack) -> Result<Box<dyn Safe + Send>, DriveError> {
        assert_eq!(space, Account::SPACE);
        let mut state = self.state.lock().unwrap();
        if state.used() + pack.bytes().len() as u64 > self.most {
            return Err(full());
        }
        state.came += 1;
        let summary = pack.summary();
        state.packs.insert(summary.id, (summary.name, pack.bytes().to_vec()));
        Ok(Box::new(InTheAccount(summary.id)))
    }

    fn stored_before(&self, _space: SpaceId, pack: &PackSummary) -> Result<Option<Box<dyn Safe + Send>>, DriveError> {
        let state = self.state.lock().unwrap();
        Ok(state.packs.contains_key(&pack.id).then(|| Box::new(InTheAccount(pack.id)) as Box<dyn Safe + Send>))
    }

    fn read(&self, _space: SpaceId, pack: PackId, part: std::ops::Range<u64>) -> Result<Vec<u8>, DriveError> {
        let state = self.state.lock().unwrap();
        let (_, bytes) = state.packs.get(&pack).ok_or_else(|| DriveError::NotFound { key: pack.to_string() })?;
        let part = usize::try_from(part.start).unwrap()..usize::try_from(part.end).unwrap();
        Ok(bytes.get(part).expect("a part of the pack").to_vec())
    }

    /// The storage hears it together with the new head. No test here has two devices that write an entry at the same moment into an account.
    fn goes_with_the_entry(&self, change: &PackChange) -> Result<(), DriveError> {
        let mut state = self.state.lock().unwrap();
        for name in &change.needs {
            let id = pack_id(name);
            assert!(state.packs.contains_key(&id), "an entry needs a pack that is not there");
            state.needed.insert(id);
        }
        for name in &change.freed {
            state.needed.remove(&pack_id(name));
        }
        Ok(())
    }

    fn takes(&self) -> Result<Takes, DriveError> {
        Ok(Takes::Plan {
            used: self.used(),
            most: self.most,
            beyond: MIB as u64,
        })
    }

    fn judge(&self) -> Judges {
        Judges::Storage
    }

    fn listed(&self, _space: SpaceId) -> Result<Vec<Listed>, DriveError> {
        let state = self.state.lock().unwrap();
        let listed = state.packs.values().map(|(name, bytes)| Listed {
            name: *name,
            since: UnixTime::from_secs(START),
            len: PackLen::new(u32::try_from(bytes.len()).unwrap()),
        });
        Ok(listed.collect())
    }

    fn delete(&self, _space: SpaceId, packs: &[PackName]) -> Option<Vec<Became>> {
        let mut state = self.state.lock().unwrap();
        let became = packs.iter().map(|name| {
            let id = pack_id(name);
            if state.needed.contains(&id) {
                Became::Stays
            } else if state.packs.remove(&id).is_some() {
                Became::Gone
            } else {
                Became::NotThere
            }
        });
        Some(became.collect())
    }
}

/// Whether the bucket has this object. For tests that look behind the drive.
pub(crate) fn is_there(shop: &Shop, key: &str) -> bool {
    Bucket::read(&shop.inner, key).unwrap().is_some()
}
