//! A device's copy of the drive index: the objects of the repository's packs,
//! this device's head commit, and the store it syncs with.
//!
//! - [`MetaRepo::pull`]: poll; read the packs that are new; move to the drive's head.
//! - [`MetaRepo::commit`]: apply changes to the head's tree, commit, publish. When another
//!   device published in the meantime, the publish merges its state in (three-way, against
//!   the merge base) and publishes the merge; conflicts go to the caller's resolver.
//! - [`MetaRepo::file_changed_since`]: the check before an upload (D52): did the file move
//!   on the drive since the version this device's copy is based on?
//! - [`MetaRepo::restore`]: puts a file back as it was in an older commit.
//!
//! A device that comes to a checkpoint cannot read in the log what was before it. Then it looks for its own head in the
//! history of the new one. Example: a sync program carries the folder of a drive between two computers, and both worked
//! without a connection. The index of the other computer comes to lie in the folder while the program is open here, and it
//! knows nothing of the files that were added here. [`MetaRepo::pull`] makes one index of the two then
//! ([`super::join`]), and it takes no head that does not have the own one behind it.
//!
//! The drive's history is the branch `refs/heads/main`. A merge commit's first
//! parent is the state the other devices published, the second this device's.
//!
//! # Keeping the copy ([`RepoOptions`])
//!
//! - **On disk** (`cache_dir`): the packs and their indexes exactly as the bucket holds them
//!   (sealed: the cache is as encrypted as the bucket), the chunks a lazy copy read, and the
//!   state - the manifest seen, its version, the highest revision seen, the head - sealed with
//!   the drive key. A copy opened from it polls with one conditional read and downloads only
//!   what is new; a damaged or foreign cache is ignored and the copy is read anew.
//! - **Lazily** (`lazy`, C6): a pull reads the indexes only; an object is read when it is
//!   needed, with one ranged GET of the ~64 KiB chunk that holds it (and its neighbours). A
//!   new device browses before the packs are downloaded. A commit (which may merge) reads
//!   every pack whole first.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fmt, fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use serde::{Deserialize, Serialize};

use super::{
    bucket::Bucket,
    join::{join_states, Joined},
    keys,
    merge::{merge_base, merge_drives, Conflict, Resolution, Resolved},
    objects::{Commit, Kind, Mode, ObjectId, Objects, Signature},
    pack::{PackIndex, PackWriter},
    seal::Sealer,
    shard,
    touched::{HearsFiles, Teller},
    tree::{apply, entry_at, segments, Change},
    wal::{
        seal_json, MetaStore, PackRef, Packs, Publish, Published, RefUpdate, RepoState, StoreSnapshot, DEFAULT_ATTEMPTS,
    },
    MetaError,
};
use crate::{
    durable,
    restore::{baseline, judge, Clock, RestoreNotice, Seen, Standing},
    DriveError,
};

/// The branch that is the drive's history.
pub const MAIN: &str = "refs/heads/main";

/// How the message of every commit ends that a program makes which asks the drive's list of what leaves
/// (`super::leaving`) before it names an old version again. A drive with a commit in its last ninety days
/// that does not end so is used by an older program, and nothing is deleted from it.
pub const MARKED: &str = "Azlin-Leaving: 1\n";

/// `message` with the mark of this program's commits ([`MARKED`]).
pub(super) fn marked(message: &str) -> String {
    format!("{}\n\n{MARKED}", message.trim_end())
}

/// The context the cached state is sealed with (it is no bucket object).
const STATE_CONTEXT: &[u8] = b"azul-storage meta: the cached state of a device";

/// The context the restore epoch is sealed with (it is no bucket object either).
const EPOCH_CONTEXT: &[u8] = b"azul-storage meta: the newest restore of the drive a device took";

/// The file of the restore epoch in the cache folder: a file of its own, so that dropping the
/// copy of a restored drive (its state, its packs) never drops the memory of the restore that made
/// it.
const EPOCH_FILE: &str = "restore-epoch";

/// The file of the objects this device's refused publishes left in the bucket, in the cache folder
/// ([`MetaStore::keep_leftovers`], sealed with the drive's key): the device's own state, written each time
/// the list changes and read at the start, so that a restart does not lose what a store is to remove
/// (X-DELTA-SYNC9-2). Dropping the copy of a restored drive leaves it: the keys it names are judged by the
/// bucket again.
const LEFTOVERS_FILE: &str = "leftovers";

/// Where a repository learns that its drive was restored: the token server's announcement as the
/// app last read it (`AzlinAccount::restore_notice`), NEVER the bucket - whoever controls the storage
/// could announce a "restore" of its own to roll a device back (ARCH28 RF45). Without a source no
/// restore is ever announced, and a bucket that serves an older manifest than the device saw is
/// [`MetaError::Rollback`] for good: an app that opens a drive of the Azlin token server gives the
/// source of that drive ([`RestoreSource::new`]), and one that cannot says why
/// ([`RestoreSource::none`]) (X-DELTA-AZDRIVE-SYNC-3: AzMail, the bridge and the command line used to
/// leave it out, and a restored drive stayed closed to them).
#[derive(Clone)]
pub struct RestoreSource {
    source: Option<Arc<dyn Fn() -> Option<RestoreNotice> + Send + Sync>>,
    /// Why there is none, when it was said.
    none_because: &'static str,
}

impl Default for RestoreSource {
    /// No source (the lower layers' options: a repository that was never given one).
    fn default() -> Self {
        RestoreSource {
            source: None,
            none_because: "not given",
        }
    }
}

impl RestoreSource {
    /// The announcements `source` gives, asked at every poll.
    pub fn new(source: impl Fn() -> Option<RestoreNotice> + Send + Sync + 'static) -> Self {
        RestoreSource {
            source: Some(Arc::new(source)),
            none_because: "",
        }
    }

    /// No source, on purpose: `why` (a sentence for a reader of the code) says what has none -
    /// a drive that is not the token server's, a provider that only reads a path, a test. In the
    /// shipped code of the apps a call carries `// gate:restore-none allow: <why> [<id>]`
    /// (`azlin-srcgate`'s `index_profile_gate`).
    #[must_use]
    pub fn none(why: &'static str) -> Self {
        RestoreSource {
            source: None,
            none_because: why,
        }
    }

    /// The newest announcement now; `None` without a source or an announcement.
    #[must_use]
    pub fn notice(&self) -> Option<RestoreNotice> {
        self.source.as_ref().and_then(|source| source())
    }

    /// Whether there is a source at all.
    #[must_use]
    pub fn is_set(&self) -> bool {
        self.source.is_some()
    }

    /// Why there is no source, as [`RestoreSource::none`] was told (`None` for a set one).
    #[must_use]
    pub fn none_because(&self) -> Option<&'static str> {
        self.source.is_none().then_some(self.none_because)
    }
}

impl fmt::Debug for RestoreSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_set() {
            f.write_str("RestoreSource(set)")
        } else {
            write!(f, "RestoreSource(none: {})", self.none_because)
        }
    }
}

impl PartialEq for RestoreSource {
    /// The same source, or both without one.
    fn eq(&self, other: &Self) -> bool {
        match (&self.source, &other.source) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl Eq for RestoreSource {}

/// What a commit became.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitOutcome {
    /// The drive's new head: this device's commit, or the merge of it.
    pub head: ObjectId,
    pub published: Published,
    /// The conflicts the merge met, with what became of them.
    pub conflicts: Vec<Resolved>,
}

/// How a device keeps its copy.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RepoOptions {
    /// A folder for the copy between runs; `None`: in memory only.
    pub cache_dir: Option<PathBuf>,
    /// Read packs chunk by chunk when objects are needed, not whole on a pull (C6).
    pub lazy: bool,
    /// Where a restore of the drive is announced ([`RestoreSource`]): the token server's word,
    /// never the bucket's. Without one a bucket that serves an older state is a rollback.
    pub restore: RestoreSource,
}

/// What the device keeps of its state in the cache.
#[derive(Serialize, Deserialize)]
struct Saved {
    store: StoreSnapshot,
    #[serde(default)]
    head: Option<String>,
}

/// Whether `name` is one plain file name as it stands: no separator, no `..`, no drive letter or
/// device name, no dot or space at its end ([`crate::key::safe_file_name`] would leave it as it is).
pub(crate) fn plain_file_name(name: &str) -> bool {
    crate::key::safe_file_name(name).as_deref() == Some(name)
}

/// Reads a cache file; `None` when there is none (or no cache).
fn read_cached(path: Option<&Path>) -> Option<Vec<u8>> {
    fs::read(path?).ok()
}

/// Writes a cache file. A cache that cannot be written (a full disk) only
/// costs downloads later: the error is dropped.
fn write_cached(path: Option<&Path>, bytes: &[u8]) {
    if let Some(path) = path {
        let _ = durable::replace(path, bytes, durable::Mode::Private);
    }
}

/// The highest manifest revision the copy kept in the cache folder `dir` has seen; 0 when there is
/// no copy there, or it does not open with `sealer` (the state is sealed with the drive's key). What
/// a manifest the bucket serves must not be older than - for a store that is opened without the
/// copy (a maintenance round) as much as for the copy itself.
pub fn cached_floor<S: Sealer>(dir: &Path, sealer: &S) -> u64 {
    read_cached(Some(dir.join("state").as_path()))
        .and_then(|sealed| sealer.open(STATE_CONTEXT, &sealed).ok())
        .and_then(|plain| serde_json::from_slice::<Saved>(&plain).ok())
        .map_or(0, |saved| saved.store.seen_revision)
}

/// The restore epoch the cache folder `dir` remembers; `None` when there is no file, or it does
/// not open with this key (the copy then counts as one that knows no restore: the next
/// announcement drops it once, which costs a download and nothing else).
fn read_epoch<S: Sealer>(dir: &Path, sealer: &S) -> Option<u64> {
    let sealed = read_cached(Some(dir.join(EPOCH_FILE).as_path()))?;
    let plain = sealer.open(EPOCH_CONTEXT, &sealed).ok()?;
    let bytes: [u8; 8] = plain.as_slice().try_into().ok()?;
    Some(u64::from_le_bytes(bytes))
}

/// The objects a device holds, and where the others are.
pub(super) struct Local {
    pub(super) objects: Objects,
    /// The live packs.
    refs: HashMap<String, PackRef>,
    /// The opened index of every live pack.
    indexes: HashMap<String, PackIndex>,
    /// The packs read whole.
    fetched: HashSet<String>,
    /// The chunks read (pack name, chunk).
    chunks: HashSet<(String, u32)>,
    /// Every id some pack holds, read or not: what a publish never packs again.
    pub(super) published: HashSet<ObjectId>,
    cache: Option<PathBuf>,
    pub(super) lazy: bool,
}

impl Local {
    fn new(options: &RepoOptions) -> Self {
        Local {
            objects: Objects::new(),
            refs: HashMap::new(),
            indexes: HashMap::new(),
            fetched: HashSet::new(),
            chunks: HashSet::new(),
            published: HashSet::new(),
            cache: options.cache_dir.clone(),
            lazy: options.lazy,
        }
    }

    /// The cache file `name` of a pack. A pack's name comes from the sealed manifest - written by
    /// whoever holds the drive's key - and is joined into a path only when it is one plain file
    /// name: no separator, no `..`, no drive letter or device name (X-DELTA-AZDRIVE-FILES-32).
    fn file(&self, name: &str) -> Option<PathBuf> {
        if !plain_file_name(name) {
            return None;
        }
        self.cache.as_ref().map(|dir| dir.join("packs").join(name))
    }

    /// The opened index of the pack `name`, from the cache or the bucket.
    fn open_index<B: Bucket, S: Sealer>(
        &self,
        pack: &PackRef,
        packs: &Packs<'_, B, S>,
    ) -> Result<PackIndex, MetaError> {
        let path = self.file(&format!("{}.idx", pack.name));
        if let Some(bytes) = read_cached(path.as_deref()) {
            if let Ok(index) = PackIndex::open(packs.sealer(), &pack.name, &bytes) {
                return Ok(index);
            }
        }
        let bytes = packs.idx_bytes(pack)?;
        let index = PackIndex::open(packs.sealer(), &pack.name, &bytes)?;
        write_cached(path.as_deref(), &bytes);
        Ok(index)
    }

    /// Brings the indexes (and, unless lazy, the objects) up to the live packs
    /// of `state`; forgets the packs that are no longer live and their cache files.
    pub(super) fn refresh<B: Bucket, S: Sealer>(
        &mut self,
        state: &RepoState,
        packs: &Packs<'_, B, S>,
    ) -> Result<(), MetaError> {
        for pack in &state.packs {
            if !self.indexes.contains_key(&pack.name) {
                let index = self.open_index(pack, packs)?;
                self.published.extend(index.entries().iter().map(|e| e.id));
                self.indexes.insert(pack.name.clone(), index);
                self.refs.insert(pack.name.clone(), pack.clone());
            }
            if !self.lazy && !self.fetched.contains(&pack.name) {
                self.fetch_whole(&pack.name, packs)?;
            }
        }
        let live: HashSet<&str> = state.packs.iter().map(|p| p.name.as_str()).collect();
        let gone: Vec<String> = self
            .indexes
            .keys()
            .filter(|name| !live.contains(name.as_str()))
            .cloned()
            .collect();
        let packs_left = !gone.is_empty();
        for name in gone {
            self.indexes.remove(&name);
            self.refs.remove(&name);
            self.fetched.remove(&name);
            self.chunks.retain(|(pack, _)| *pack != name);
            if let Some(dir) = self.cache.as_ref().map(|d| d.join("packs")) {
                if let Ok(files) = fs::read_dir(&dir) {
                    let prefix = format!("{name}.");
                    for file in files.flatten() {
                        if file.file_name().to_string_lossy().starts_with(&prefix) {
                            let _ = fs::remove_file(file.path());
                        }
                    }
                }
            }
        }
        if packs_left {
            // What the live packs hold, and no more: an object only a pack that left the bucket
            // held (a restore lost it) is packed again by the next commit that reaches it. It was
            // only ever added to, so a commit after such a loss named blobs no pack held
            // (X-AR5a-24).
            self.published = self
                .indexes
                .values()
                .flat_map(|index| index.entries().iter().map(|e| e.id))
                .collect();
        }
        Ok(())
    }

    /// Forgets the whole copy - the objects, the packs, what is published - and the files of it in
    /// the cache folder (the state and the packs; the restore epoch stays, it is the memory of why).
    /// A restore the token server announced: what the drive serves is not what this copy came from.
    fn reset(&mut self) {
        self.objects = Objects::new();
        self.refs.clear();
        self.indexes.clear();
        self.fetched.clear();
        self.chunks.clear();
        self.published.clear();
        if let Some(dir) = &self.cache {
            // collapse-ok: a cache file that cannot be removed is only stale: the state is written
            // anew by the next save, and a pack is checked against its own ids when it is read.
            let _ = fs::remove_dir_all(dir.join("packs"));
            let _ = fs::remove_file(dir.join("state"));
        }
    }

    /// Reads the live pack `name` whole, from the cache or the bucket.
    fn fetch_whole<B: Bucket, S: Sealer>(
        &mut self,
        name: &str,
        packs: &Packs<'_, B, S>,
    ) -> Result<(), MetaError> {
        let pack = self.refs.get(name).cloned().ok_or_else(|| MetaError::Corrupt {
            key: name.to_string(),
            reason: "a pack the device does not know".to_string(),
        })?;
        let path = self.file(&format!("{name}.pack"));
        let index = self.indexes.get(name).ok_or_else(|| MetaError::Corrupt {
            key: name.to_string(),
            reason: "a pack without its index".to_string(),
        })?;
        // The cached copy, unless it is damaged: then the bucket's.
        let cached = read_cached(path.as_deref())
            .filter(|bytes| bytes.len() as u64 == pack.pack_size)
            .is_some_and(|bytes| {
                index
                    .read_into(packs.sealer(), &bytes, &mut self.objects)
                    .is_ok()
            });
        if !cached {
            let bytes = packs.pack_bytes(&pack)?;
            index.read_into(packs.sealer(), &bytes, &mut self.objects)?;
            write_cached(path.as_deref(), &bytes);
        }
        self.fetched.insert(name.to_string());
        Ok(())
    }

    /// Reads every live pack whole (a lazy copy before it merges).
    pub(super) fn fetch_all<B: Bucket, S: Sealer>(
        &mut self,
        packs: &Packs<'_, B, S>,
    ) -> Result<(), MetaError> {
        let names: Vec<String> = self
            .refs
            .keys()
            .filter(|name| !self.fetched.contains(*name))
            .cloned()
            .collect();
        for name in names {
            self.fetch_whole(&name, packs)?;
        }
        Ok(())
    }

    /// Makes the objects `ids` local. In a lazy copy: the chunks that hold them,
    /// one ranged read each (several wanted objects in one chunk cost one read).
    /// An id no live pack holds is [`MetaError::MissingObject`].
    pub(super) fn ensure<B: Bucket, S: Sealer>(
        &mut self,
        ids: &[ObjectId],
        packs: &Packs<'_, B, S>,
    ) -> Result<(), MetaError> {
        let mut wanted: BTreeSet<(String, u32)> = BTreeSet::new();
        for id in ids {
            if self.objects.contains(id) {
                continue;
            }
            let found = self
                .indexes
                .iter()
                .find_map(|(name, index)| index.find(id).map(|e| (name.clone(), e.chunk)));
            match found {
                Some(chunk) => {
                    wanted.insert(chunk);
                }
                None => return Err(MetaError::MissingObject { id: id.to_hex() }),
            }
        }
        for (name, chunk) in wanted {
            let path = self.file(&format!("{name}.{chunk}.chunk"));
            let pack = self.refs.get(&name).cloned().ok_or_else(|| MetaError::Corrupt {
                key: name.clone(),
                reason: "a pack the device does not know".to_string(),
            })?;
            let index = self.indexes.get(&name).ok_or_else(|| MetaError::Corrupt {
                key: name.clone(),
                reason: "a pack without its index".to_string(),
            })?;
            // The cached chunk, unless it is damaged: then the bucket's.
            let opened = read_cached(path.as_deref())
                .and_then(|sealed| index.open_chunk(packs.sealer(), chunk, &sealed).ok());
            let plain = match opened {
                Some(plain) => plain,
                None => {
                    let sealed = packs.read_chunk(&pack, index, chunk)?;
                    let plain = index.open_chunk(packs.sealer(), chunk, &sealed)?;
                    write_cached(path.as_deref(), &sealed);
                    plain
                }
            };
            add_chunk(index, chunk, &plain, &mut self.objects)?;
            self.chunks.insert((name, chunk));
        }
        Ok(())
    }

    /// Whether the head `theirs` has the commit `ours` in its history, or is that commit. The commits on the way are made
    /// local; in a full copy they are.
    pub(super) fn goes_on_from<B: Bucket, S: Sealer>(
        &mut self,
        ours: &ObjectId,
        theirs: Option<&ObjectId>,
        packs: &Packs<'_, B, S>,
    ) -> Result<bool, MetaError> {
        let mut seen = HashSet::new();
        let mut next: Vec<ObjectId> = theirs.into_iter().copied().collect();
        while !next.is_empty() {
            if next.contains(ours) {
                return Ok(true);
            }
            self.ensure(&next, packs)?;
            let mut before = Vec::new();
            for id in &next {
                before.extend(self.objects.commit(id)?.parents.into_iter().filter(|parent| seen.insert(*parent)));
            }
            next = before;
        }
        Ok(false)
    }

    /// Loads what the cache folder holds of the live packs of `state`, without the
    /// bucket (an offline open): every index (missing one: the cache cannot open the
    /// copy), the packs read whole, the chunks read so far.
    fn load_cached<S: Sealer>(&mut self, state: &RepoState, sealer: &S) -> Result<(), MetaError> {
        for pack in &state.packs {
            let not_cached = || MetaError::Corrupt {
                key: pack.name.clone(),
                reason: "a pack whose index is not in the cache".to_string(),
            };
            let idx = read_cached(self.file(&format!("{}.idx", pack.name)).as_deref())
                .ok_or_else(not_cached)?;
            let index = PackIndex::open(sealer, &pack.name, &idx)?;
            self.published.extend(index.entries().iter().map(|e| e.id));
            let whole = read_cached(self.file(&format!("{}.pack", pack.name)).as_deref())
                .filter(|bytes| bytes.len() as u64 == pack.pack_size)
                .is_some_and(|bytes| index.read_into(sealer, &bytes, &mut self.objects).is_ok());
            if whole {
                self.fetched.insert(pack.name.clone());
            } else {
                for chunk in 0..index.chunk_count() {
                    let path = self.file(&format!("{}.{chunk}.chunk", pack.name));
                    let Some(sealed) = read_cached(path.as_deref()) else {
                        continue;
                    };
                    if let Ok(plain) = index.open_chunk(sealer, chunk, &sealed) {
                        if add_chunk(&index, chunk, &plain, &mut self.objects).is_ok() {
                            self.chunks.insert((pack.name.clone(), chunk));
                        }
                    }
                }
            }
            self.refs.insert(pack.name.clone(), pack.clone());
            self.indexes.insert(pack.name.clone(), index);
        }
        Ok(())
    }

    /// Makes the objects to read the folder `path` (`""`: the root) of the tree
    /// `root` local: the trees on the way (one shard of a sharded folder), the
    /// folder whole and, with `files`, the blobs of its files. The folder's
    /// tree id, or `None` when there is no folder there.
    pub(super) fn ensure_folder<B: Bucket, S: Sealer>(
        &mut self,
        root: &ObjectId,
        path: &str,
        files: bool,
        packs: &Packs<'_, B, S>,
    ) -> Result<Option<ObjectId>, MetaError> {
        self.ensure(&[*root], packs)?;
        let mut folder = *root;
        if !path.is_empty() {
            for part in segments(path)? {
                let Some(entry) = self.ensure_lookup(&folder, part, packs)? else {
                    return Ok(None);
                };
                if entry.0 != Mode::Tree {
                    return Ok(None);
                }
                self.ensure(&[entry.1], packs)?;
                folder = entry.1;
            }
        }
        let shard_ids: Vec<ObjectId> = shard::shards(&self.objects.tree(&folder)?)
            .iter()
            .map(|e| e.id)
            .collect();
        self.ensure(&shard_ids, packs)?;
        if files {
            let blobs: Vec<ObjectId> = shard::read_folder(&self.objects, &folder)?
                .entries()
                .iter()
                .filter(|e| e.mode == Mode::File)
                .map(|e| e.id)
                .collect();
            self.ensure(&blobs, packs)?;
        }
        Ok(Some(folder))
    }

    /// The entry `name` of the (local) folder tree `folder`, reading the one
    /// shard it is in when the folder is sharded.
    fn ensure_lookup<B: Bucket, S: Sealer>(
        &mut self,
        folder: &ObjectId,
        name: &str,
        packs: &Packs<'_, B, S>,
    ) -> Result<Option<(Mode, ObjectId)>, MetaError> {
        let raw = self.objects.tree(folder)?;
        if shard::is_sharded(&raw) {
            if let Some(held) = raw.get(&shard::shard_of(name)) {
                self.ensure(&[held.id], packs)?;
            }
        }
        Ok(shard::lookup(&self.objects, folder, name)?.map(|e| (e.mode, e.id)))
    }

    /// Makes the objects to read the entry at `path` of the tree `root` local:
    /// the trees on the way and, for a file, its blob.
    pub(super) fn ensure_entry<B: Bucket, S: Sealer>(
        &mut self,
        root: &ObjectId,
        path: &str,
        packs: &Packs<'_, B, S>,
    ) -> Result<(), MetaError> {
        let parts = segments(path)?;
        let (name, folders) = parts.split_last().ok_or_else(|| MetaError::Corrupt {
            key: path.to_string(),
            reason: "an empty path".to_string(),
        })?;
        let Some(folder) = self.ensure_folder(root, &folders.join("/"), false, packs)? else {
            return Ok(());
        };
        if let Some((Mode::File, blob)) = self.ensure_lookup(&folder, name, packs)? {
            self.ensure(&[blob], packs)?;
        }
        Ok(())
    }

    /// Notes a pack this device wrote and published: its objects are local; the
    /// cache keeps a sealed copy (the same name; the bucket's has other nonces).
    fn add_own<S: Sealer>(
        &mut self,
        pack: &PackRef,
        ids: &[ObjectId],
        sealer: &S,
    ) -> Result<(), MetaError> {
        let mut writer = PackWriter::new();
        for id in ids {
            writer.add_from(&self.objects, id)?;
        }
        // Under the name the pack has in the manifest: a pack that was given another name than
        // its objects' ordinary one opens only under its own.
        let sealed = writer.seal_as(sealer, &pack.name)?;
        let index = PackIndex::open(sealer, &sealed.name, &sealed.idx)?;
        write_cached(self.file(&format!("{}.idx", pack.name)).as_deref(), &sealed.idx);
        write_cached(self.file(&format!("{}.pack", pack.name)).as_deref(), &sealed.pack);
        self.published.extend(ids.iter().copied());
        self.indexes.insert(pack.name.clone(), index);
        self.refs.insert(pack.name.clone(), pack.clone());
        self.fetched.insert(pack.name.clone());
        Ok(())
    }
}

/// Every object of chunk `chunk` (opened: `plain`) of the pack `index` describes, checked,
/// into `objects`.
fn add_chunk(
    index: &PackIndex,
    chunk: u32,
    plain: &[u8],
    objects: &mut Objects,
) -> Result<(), MetaError> {
    for entry in index.entries().iter().filter(|e| e.chunk == chunk) {
        let body = index.object_in_chunk(entry, plain)?;
        objects.insert_checked(entry.id, entry.kind, body)?;
    }
    Ok(())
}

/// Whether `e` says the bucket could not be reached (no network, no answer):
/// a copy from the cache can still be read.
pub(super) fn unreachable(e: &MetaError) -> bool {
    matches!(e, MetaError::Drive(DriveError::Transport(_)))
}

/// The drive's head as the state names it.
pub(super) fn remote_head(state: &RepoState) -> Result<Option<ObjectId>, MetaError> {
    match state.refs.get(MAIN) {
        None => Ok(None),
        Some(hex) => ObjectId::from_hex(hex).map(Some).ok_or_else(|| MetaError::Corrupt {
            key: MAIN.to_string(),
            reason: "not an object id".to_string(),
        }),
    }
}

/// Every object reachable from `head` that no pack holds yet. A published
/// object's whole closure is published (every pack carries closures), so the
/// walk stops there.
pub(super) fn unpublished(
    objects: &Objects,
    head: &ObjectId,
    published: &HashSet<ObjectId>,
) -> Result<Vec<ObjectId>, MetaError> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut stack = vec![*head];
    while let Some(id) = stack.pop() {
        if published.contains(&id) || !seen.insert(id) {
            continue;
        }
        let (kind, _) = objects
            .get(&id)
            .ok_or_else(|| MetaError::MissingObject { id: id.to_hex() })?;
        match kind {
            Kind::Commit => {
                let commit = objects.commit(&id)?;
                stack.push(commit.tree);
                stack.extend(commit.parents);
            }
            Kind::Tree => stack.extend(objects.tree(&id)?.entries().iter().map(|e| e.id)),
            Kind::Blob => {}
        }
        out.push(id);
    }
    Ok(out)
}

/// Whether `ancestor` is `id` or comes before it.
pub(super) fn is_ancestor(objects: &Objects, ancestor: &ObjectId, id: &ObjectId) -> Result<bool, MetaError> {
    let mut seen = HashSet::new();
    let mut stack = vec![*id];
    while let Some(next) = stack.pop() {
        if next == *ancestor {
            return Ok(true);
        }
        if seen.insert(next) {
            stack.extend(objects.commit(&next)?.parents);
        }
    }
    Ok(false)
}

/// What a poll did to the copy.
enum Pulled {
    /// It is as it was.
    Same,
    /// It is at a newer head, and that one goes on from the head it was at.
    Moved,
    /// The index does not go on from this copy, and the objects that would bring the two together are in the bucket no more.
    /// The copy is as it was.
    OursIsGone(ObjectId),
}

/// One device's copy of the drive index.
pub struct MetaRepo<B: Bucket, S: Sealer> {
    pub(super) store: MetaStore<B, S>,
    pub(super) local: Local,
    pub(super) head: Option<ObjectId>,
    /// Shown in conflict copies and commits ("Laptop").
    pub(super) device_name: String,
    /// Opened from the cache without the bucket; the next pull that reaches it ends it.
    offline: bool,
    /// Where a restore of the drive is announced.
    restore: RestoreSource,
    /// The newest restore of the drive this copy took ([`RestoreNotice::epoch`]); a copy made
    /// after a restore starts at its epoch ([`baseline`]).
    epoch: u64,
    /// Whoever hears which files a change touches.
    pub(super) told: Option<Teller>,
    /// A test's program from before the list of what leaves: its commits have no mark and it asks nothing.
    #[cfg(test)]
    pub(crate) older_program: bool,
}

impl<B: Bucket, S: Sealer> MetaRepo<B, S> {
    /// How this program's commits say what they are.
    pub(super) fn message(&self, message: &str) -> String {
        #[cfg(test)]
        if self.older_program {
            return format!("{}\n", message.trim_end());
        }
        marked(message)
    }

    fn with_store(store: MetaStore<B, S>, device_name: &str, options: &RepoOptions) -> Self {
        // A device with a cache folder keeps the journal of its leftovers there; one without has it in memory.
        let store = match options.cache_dir.as_deref() {
            Some(dir) => {
                let file = dir.join(LEFTOVERS_FILE);
                // collapse-ok: a journal that cannot be read is no list of leftovers: the orphan sweep finds
                // what it named, and nothing is removed on the word of a file that did not open.
                let saved = read_cached(Some(file.as_path()));
                store.keep_leftovers(saved.as_deref(), move |sealed| {
                    write_cached(Some(file.as_path()), sealed);
                })
            }
            None => store,
        };
        MetaRepo {
            store,
            local: Local::new(options),
            head: None,
            device_name: device_name.to_string(),
            offline: false,
            restore: options.restore.clone(),
            epoch: 0,
            told: None,
            #[cfg(test)]
            older_program: false,
        }
    }

    /// From now on `hears` hears before each change which files it touches ([`HearsFiles`]).
    #[must_use]
    pub fn telling(mut self, hears: Arc<dyn HearsFiles>) -> Self {
        self.told = Some(Teller::new(hears));
        self
    }

    /// Creates the drive index in `bucket`. `device_id` names this device in
    /// the log, `device_name` in commits and conflict copies.
    pub fn create(bucket: B, sealer: S, device_id: &str, device_name: &str) -> Result<Self, MetaError> {
        MetaRepo::create_with(bucket, sealer, device_id, device_name, &RepoOptions::default())
    }

    /// [`MetaRepo::create`] with a cache folder or a lazy copy.
    pub fn create_with(
        bucket: B,
        sealer: S,
        device_id: &str,
        device_name: &str,
        options: &RepoOptions,
    ) -> Result<Self, MetaError> {
        let store = MetaStore::create(bucket, sealer, device_id)?;
        let mut repo = MetaRepo::with_store(store, device_name, options);
        // A drive made now starts at the restore epoch there is (an announcement from before
        // never excuses a rollback after it).
        repo.epoch = baseline(repo.restore.notice().as_ref());
        repo.save();
        Ok(repo)
    }

    /// Opens the drive index in `bucket` and reads it up to its head.
    pub fn open(bucket: B, sealer: S, device_id: &str, device_name: &str) -> Result<Self, MetaError> {
        MetaRepo::open_with(bucket, sealer, device_id, device_name, &RepoOptions::default())
    }

    /// [`MetaRepo::open`] from a cache folder (only what is new is downloaded),
    /// or as a lazy copy.
    pub fn open_with(
        bucket: B,
        sealer: S,
        device_id: &str,
        device_name: &str,
        options: &RepoOptions,
    ) -> Result<Self, MetaError> {
        let saved = options
            .cache_dir
            .as_deref()
            .and_then(|dir| read_cached(Some(dir.join("state").as_path())))
            .and_then(|sealed| sealer.open(STATE_CONTEXT, &sealed).ok())
            .and_then(|plain| serde_json::from_slice::<Saved>(&plain).ok());
        let from_cache = saved.is_some();
        // The head this device was at when it was used last: the poll below looks for it behind the drive's.
        let was_at = saved
            .as_ref()
            .and_then(|saved| saved.head.as_deref())
            .and_then(ObjectId::from_hex);
        // The restore this copy took last. A cached copy with no epoch of its own (made before
        // there was one, or one that does not open) knows no restore: the first announcement
        // drops it. A copy made now starts at the epoch the drive has.
        let cached_epoch = options
            .cache_dir
            .as_deref()
            .and_then(|dir| read_epoch(dir, &sealer));
        let epoch = match (cached_epoch, from_cache) {
            (Some(epoch), _) => epoch,
            (None, true) => 0,
            (None, false) => baseline(options.restore.notice().as_ref()),
        };
        let store = match saved {
            Some(saved) => MetaStore::resume(bucket, sealer, device_id, saved.store),
            None => MetaStore::open(bucket, sealer, device_id)?,
        };
        let mut repo = MetaRepo::with_store(store, device_name, options);
        repo.epoch = epoch;
        repo.head = was_at;
        match repo.poll() {
            Ok(Pulled::Same | Pulled::Moved) => Ok(repo),
            // The index of another computer took the place of this one while the program was closed, for so long that the
            // objects of this one were cleared away. There is nothing left to join, so the drive opens as on a new device.
            Ok(Pulled::OursIsGone(_)) => {
                repo.head = None;
                repo.store.jump_is_settled();
                repo.pull().map(|_| repo)
            }
            // No bucket: the copy the cache holds, as it was when it was saved.
            Err(e) if from_cache && unreachable(&e) => {
                // A copy that is not whole (the program was ended while it wrote it) opens with the next
                // connection. The drive is not damaged for that: what is wrong is that it is out of reach.
                if repo.local.load_cached(repo.store.state(), repo.store.sealer()).is_err() {
                    return Err(e);
                }
                let head = remote_head(repo.store.state())?;
                if head.is_some_and(|head| !repo.local.objects.contains(&head)) {
                    return Err(e);
                }
                repo.head = head;
                repo.offline = true;
                Ok(repo)
            }
            Err(e) => Err(e),
        }
    }

    /// Writes the state to the cache folder (when there is one).
    pub(super) fn save(&self) {
        let Some(dir) = &self.local.cache else {
            return;
        };
        let saved = Saved {
            store: self.store.snapshot(),
            head: self.head.map(|h| h.to_hex()),
        };
        let Ok(plain) = serde_json::to_vec(&saved) else {
            return;
        };
        if let Ok(sealed) = self.store.sealer().seal(STATE_CONTEXT, &plain) {
            write_cached(Some(dir.join("state").as_path()), &sealed);
        }
        self.save_epoch();
    }

    /// Writes the restore epoch to the cache folder (when there is one).
    fn save_epoch(&self) {
        let Some(dir) = &self.local.cache else {
            return;
        };
        if let Ok(sealed) = self
            .store
            .sealer()
            .seal(EPOCH_CONTEXT, &self.epoch.to_le_bytes())
        {
            write_cached(Some(dir.join(EPOCH_FILE).as_path()), &sealed);
        }
    }

    /// The newest restore of the drive this copy took: 0 for a copy that knows none, else the
    /// epoch of the announcement ([`RestoreNotice::epoch`]) that dropped it - or that the drive
    /// had when the copy was made.
    #[must_use]
    pub fn restore_epoch(&self) -> u64 {
        self.epoch
    }

    /// Whether some live pack holds the object `id`: a commit that reaches it does not pack it
    /// again.
    #[must_use]
    pub fn holds_published(&self, id: &ObjectId) -> bool {
        self.local.published.contains(id)
    }

    /// The drive was restored and the token server said so: this copy is of a drive that no
    /// longer is. Everything the device knows of it is dropped - the sealed state with the highest
    /// revision it saw, the packs it cached, the objects it read, what it believed published - and
    /// the epoch is remembered, so the announcement is taken once. The next poll reads the manifest
    /// whole, as a device new to the drive does.
    fn forget_copy(&mut self, notice: &RestoreNotice) {
        self.store.forget_state();
        self.local.reset();
        self.head = None;
        self.offline = false;
        self.epoch = notice.epoch;
        self.save_epoch();
    }

    /// Takes an announced restore that this copy has not taken yet: [`crate::restore::judge`]
    /// decides (a newer epoch that covers the drive, whatever revision the bucket serves - another
    /// device may have committed on top of the restored state already). Whether the copy was
    /// dropped: the head is gone then, and the next [`MetaRepo::pull`] reads the drive anew.
    pub(super) fn take_restore(&mut self) -> bool {
        let notice = self.restore.notice();
        let seen = Seen {
            epoch: self.epoch,
            clock: self.store.seen_revision(),
        };
        match judge(&seen, seen.clock, Clock::Shared, notice.as_ref(), "") {
            Standing::Restored(notice) => {
                self.forget_copy(&notice);
                true
            }
            Standing::InSync | Standing::Behind | Standing::Rollback { .. } => false,
        }
    }

    /// Whether the copy was opened from the cache without reaching the bucket (reads
    /// work from the copy; changes need the bucket). The next pull that reaches it ends it.
    #[must_use]
    pub fn is_offline(&self) -> bool {
        self.offline
    }

    /// Sets the store's clock (seconds since 1970): the tests' time.
    #[must_use]
    pub fn with_clock(mut self, clock: impl Fn() -> u64 + Send + Sync + 'static) -> Self {
        self.store = self.store.with_clock(clock);
        self
    }

    #[must_use]
    pub fn store(&self) -> &MetaStore<B, S> {
        &self.store
    }

    /// The store, for maintenance (checkpoints, leases, compaction).
    pub fn store_mut(&mut self) -> &mut MetaStore<B, S> {
        &mut self.store
    }

    /// The objects this device holds (in a lazy copy: the ones read so far).
    #[must_use]
    pub fn objects(&self) -> &Objects {
        &self.local.objects
    }

    /// This device's head commit; `None` before anything was committed.
    #[must_use]
    pub fn head(&self) -> Option<ObjectId> {
        self.head
    }

    /// The root tree of the head.
    pub fn root(&self) -> Result<Option<ObjectId>, MetaError> {
        self.head
            .map(|head| self.local.objects.commit(&head).map(|c| c.tree))
            .transpose()
    }

    /// Stores a file's bytes (a pointer file, the policy) as a blob; its id for
    /// [`Change::Put`].
    pub fn write_blob(&mut self, bytes: &[u8]) -> ObjectId {
        self.local.objects.write_blob(bytes)
    }

    /// Polls the drive: reads the new packs (in a lazy copy: their indexes and
    /// the head's commit and root folder) and moves to the drive's head.
    /// Whether anything changed.
    ///
    /// A restore of the drive that the token server announced since this copy was made
    /// ([`RepoOptions::restore`]) drops the copy first and reads the restored drive anew, once.
    /// A bucket that serves an older manifest than the device saw, with no announcement, is
    /// [`MetaError::Rollback`]: refused, and nothing is changed.
    ///
    /// An index that does not go on from this copy is joined with it, so the files that this device added stay in the
    /// index. When the objects for that are in the bucket no more, the poll is [`MetaError::MissingObject`] and the copy
    /// stays as it was.
    pub fn pull(&mut self) -> Result<bool, MetaError> {
        match self.poll()? {
            Pulled::Same => Ok(false),
            Pulled::Moved => Ok(true),
            Pulled::OursIsGone(ours) => Err(MetaError::MissingObject { id: ours.to_hex() }),
        }
    }

    fn poll(&mut self) -> Result<Pulled, MetaError> {
        let mut changed = self.take_restore();
        for _ in 0..DEFAULT_ATTEMPTS {
            changed |= self.store.sync()?.changed;
            let packs = self.store.packs();
            self.local.refresh(self.store.state(), &packs)?;
            let remote = remote_head(self.store.state())?;
            if let (Some(before), Some(ours)) = (self.store.before_jump(), self.head) {
                if !self.local.goes_on_from(&ours, remote.as_ref(), &packs)? {
                    let sealer = self.store.sealer();
                    let own = seal_json(sealer, keys::MANIFEST, before)?;
                    // The two become one in the bucket. The next round reads what lies there then.
                    match join_states(self.store.bucket(), (&own, sealer), sealer, &self.device_name, 0)? {
                        Joined::Follows | Joined::Both => continue,
                        Joined::Gone | Joined::Older => return Ok(Pulled::OursIsGone(ours)),
                    }
                }
            }
            if let Some(head) = remote {
                self.local.ensure(&[head], &packs)?;
                let root = self.local.objects.commit(&head)?.tree;
                self.local.ensure_folder(&root, "", false, &packs)?;
            }
            changed |= remote != self.head;
            // Every commit of this device is published when `commit` returns. So the drive's head is at or after this
            // copy's: the log said so, or its history did just now.
            self.head = remote;
            self.store.jump_is_settled();
            self.offline = false;
            self.save();
            return Ok(if changed { Pulled::Moved } else { Pulled::Same });
        }
        Err(MetaError::Contended {
            attempts: DEFAULT_ATTEMPTS,
        })
    }

    /// Makes what reading the entry at `path` needs local: the trees on the
    /// way and, for a file, its blob. In a full copy nothing is read.
    pub fn ensure_entry(&mut self, path: &str) -> Result<(), MetaError> {
        let Some(root) = self.root()? else {
            return Ok(());
        };
        let packs = self.store.packs();
        self.local.ensure_entry(&root, path, &packs)
    }

    /// Reads every pack whole (a lazy copy becomes a full one).
    pub fn fetch_all(&mut self) -> Result<(), MetaError> {
        let packs = self.store.packs();
        self.local.fetch_all(&packs)
    }

    /// Makes what the folder `path` (`""`: the root) shows local - its trees
    /// and, with `files`, its files' blobs - and returns its tree; `None` when
    /// there is no such folder. In a full copy nothing is read.
    pub fn ensure_folder(&mut self, path: &str, files: bool) -> Result<Option<ObjectId>, MetaError> {
        let Some(root) = self.root()? else {
            return Ok(None);
        };
        let packs = self.store.packs();
        self.local.ensure_folder(&root, path, files, &packs)
    }

    pub(super) fn signature(&self) -> Signature {
        let now = i64::try_from(self.store.now()).unwrap_or(0);
        Signature {
            name: self.device_name.clone(),
            email: self.store.device().to_string(),
            time: now,
            offset_minutes: 0,
        }
    }

    /// Applies `changes` to the head's tree, commits and publishes. When the
    /// drive moved on, merges with it (`resolve` decides each conflict; an
    /// unattended sync passes [`super::merge::keep_both`]).
    pub fn commit(
        &mut self,
        changes: &[Change],
        message: &str,
        resolve: &mut dyn FnMut(&Conflict) -> Resolution,
    ) -> Result<CommitOutcome, MetaError> {
        // A restore announced since the last poll: the copy is read anew first, so the commit is
        // made on the restored drive's head and not on a head the restore lost.
        // An index that went on past this copy, and whose head was not taken yet, is settled first, too.
        if self.take_restore() || self.store.before_jump().is_some() {
            self.pull()?;
        }
        if self.local.lazy {
            self.fetch_all()?;
        }
        let root = self.root()?;
        let tree = apply(&mut self.local.objects, root.as_ref(), changes)?;
        let signature = self.signature();
        let said = self.message(message);
        let said_merge = self.message(&format!("Merge: {message}"));
        let mine = self.local.objects.write_commit(&Commit {
            tree,
            parents: self.head.into_iter().collect(),
            author: signature.clone(),
            committer: signature.clone(),
            message: said,
        });

        let device_name = self.device_name.clone();
        #[cfg(all(test, feature = "encryption"))]
        let asks = !self.older_program;
        #[cfg(all(not(test), feature = "encryption"))]
        let asks = true;
        #[cfg(feature = "encryption")]
        let mut asked = None;
        let (local, told) = (&mut self.local, &mut self.told);
        let mut outcome: Option<(ObjectId, Vec<Resolved>, Vec<ObjectId>)> = None;
        let result = self.store.publish_with(|state, packs| {
            local.refresh(state, packs)?;
            if local.lazy {
                local.fetch_all(packs)?;
            }
            let objects = &mut local.objects;
            let remote = remote_head(state)?;
            // A version put back must still be there, on this attempt: the manifest was read just now, and
            // whoever deletes moves it first.
            #[cfg(feature = "encryption")]
            if asks {
                let tree = remote
                    .map(|remote| objects.commit(&remote).map(|commit| commit.tree))
                    .transpose()?;
                super::leaving::refuse_gone(
                    packs,
                    objects,
                    tree.as_ref(),
                    changes,
                    &mut asked,
                )?;
            }
            let (head, conflicts) = match remote {
                None => (mine, Vec::new()),
                Some(remote) if is_ancestor(objects, &remote, &mine)? => (mine, Vec::new()),
                Some(remote) if is_ancestor(objects, &mine, &remote)? => {
                    // Already on the drive: nothing to publish.
                    outcome = Some((remote, Vec::new(), Vec::new()));
                    return Ok(None);
                }
                Some(remote) => {
                    let base = merge_base(objects, &mine, &remote)?;
                    let base_tree = match base {
                        Some(base) => Some(objects.commit(&base)?.tree),
                        None => None,
                    };
                    let theirs_tree = objects.commit(&remote)?.tree;
                    let merged = merge_drives(
                        objects,
                        base_tree.as_ref(),
                        &tree,
                        &theirs_tree,
                        &device_name,
                        &mut *resolve,
                    )?;
                    let merge = objects.write_commit(&Commit {
                        tree: merged.tree,
                        parents: vec![remote, mine],
                        author: signature.clone(),
                        committer: signature.clone(),
                        message: said_merge.clone(),
                    });
                    (merge, merged.conflicts)
                }
            };
            let new_objects = unpublished(objects, &head, &local.published)?;
            let mut writer = PackWriter::new();
            for id in &new_objects {
                writer.add_from(&local.objects, id)?;
            }
            if let Some(told) = told.as_mut() {
                told.tell(local, packs, remote.as_ref(), &head)?;
            }
            outcome = Some((head, conflicts, new_objects));
            Ok(Some(Publish {
                pack: Some(writer),
                updates: vec![RefUpdate {
                    name: MAIN.to_string(),
                    old: remote.map(|r| r.to_hex()),
                    new: Some(head.to_hex()),
                }],
                message: message.to_string(),
            }))
        })?;
        let (head, conflicts, packed) = outcome.ok_or_else(|| MetaError::Corrupt {
            key: MAIN.to_string(),
            reason: "a publish without a head".to_string(),
        })?;
        let landed = self.landed(result, &packed)?;
        // It is a merge with whatever the drive had, or it stands behind the drive's head.
        self.head = Some(head);
        self.store.jump_is_settled();
        self.save();
        Ok(CommitOutcome {
            head,
            published: landed,
            conflicts,
        })
    }

    /// Notes what a publish wrote (its pack is this device's) and what it
    /// became; for a publish of nothing, the head it found.
    pub(super) fn landed(
        &mut self,
        result: Option<Published>,
        packed: &[ObjectId],
    ) -> Result<Published, MetaError> {
        let landed = match result {
            Some(landed) => landed,
            None => Published {
                seq: self.store.state().head_seq,
                pack: None,
                attempts: 1,
            },
        };
        if let Some(pack) = &landed.pack {
            self.local.add_own(pack, packed, self.store.sealer())?;
        }
        Ok(landed)
    }

    /// Whether the entry at `path` differs between the commit `base` (the
    /// version a local copy is based on) and the head: the check before an
    /// upload (D52). Pull first to compare with the drive as it is now.
    pub fn file_changed_since(&self, path: &str, base: &ObjectId) -> Result<bool, MetaError> {
        let objects = &self.local.objects;
        let then = entry_at(objects, &objects.commit(base)?.tree, path)?;
        let now = match self.root()? {
            Some(root) => entry_at(objects, &root, path)?,
            None => None,
        };
        Ok(then != now)
    }

    /// The commits of the head back to the first, following first parents
    /// (the drive's own history), newest first. A lazy copy reads every pack
    /// first ([`MetaRepo::fetch_all`]).
    pub fn history(&self) -> Result<Vec<(ObjectId, Commit)>, MetaError> {
        let mut out = Vec::new();
        let mut next = self.head;
        while let Some(id) = next {
            let commit = self.local.objects.commit(&id)?;
            next = commit.parents.first().copied();
            out.push((id, commit));
        }
        Ok(out)
    }

    /// The file at `path` as it was in the commit `at`; `None` when there was none.
    pub fn file_at(&self, at: &ObjectId, path: &str) -> Result<Option<ObjectId>, MetaError> {
        let objects = &self.local.objects;
        let tree = objects.commit(at)?.tree;
        Ok(entry_at(objects, &tree, path)?
            .filter(|e| e.mode == Mode::File)
            .map(|e| e.id))
    }

    /// Puts the file at `path` back as it was in the commit `at` (deletes it
    /// when it was not there), as a new commit.
    pub fn restore(
        &mut self,
        path: &str,
        at: &ObjectId,
        resolve: &mut dyn FnMut(&Conflict) -> Resolution,
    ) -> Result<CommitOutcome, MetaError> {
        let change = match self.file_at(at, path)? {
            Some(id) => Change::Put {
                path: path.to_string(),
                id,
            },
            None => Change::Delete {
                path: path.to_string(),
            },
        };
        self.commit(&[change], &format!("Restore {path}"), resolve)
    }
}

#[cfg(test)]
#[path = "repo_apart_test.rs"]
mod repo_apart_test;
